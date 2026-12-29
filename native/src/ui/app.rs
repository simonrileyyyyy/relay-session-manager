// The window: session list, header, the open session (terminal and chat), limits, menus.
use super::backend::{ask, send};
use super::bricks;
use super::tiles::{self, Fold};
use super::rewind::{stage, Search, Stage, Step};
use super::card::{Card, Moved};
use super::chat::{ChatEvent, ChatView};
use super::crew::{Do as CrewDo, Hand, Live};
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

/// Continuing the sessions that were running when Relay closed (Settings, "Continue sessions").
#[derive(Default)]
struct Again {
    ready: bool,
    left: Vec<String>,
    front: Option<String>,
    /// the Relay that ran them
    owner: u32,
    waited: u32,
    next: Option<Instant>,
    saved: Value,
    changed: Option<Instant>,
    /// what ran on while Relay restarted, and what was written but not sent
    kept: Vec<Value>,
    unsent: Value,
}
fn ids_of(v: &Value) -> Vec<String> { v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() }
/// What starts Claude in the mode its screen showed.
fn mode_opts(seen: Option<&str>) -> Map<String, Value> {
    let m = match seen { Some("Auto") => "auto", Some("Accept edits") => "acceptEdits", Some("Plan") => "plan", Some("Manual") => "manual", _ => return Map::new() };
    Map::from_iter([("permissionMode".to_string(), json!(m))])
}
/// Whether process `pid` is a Relay that is still open.
#[cfg(windows)]
pub fn relay_runs(pid: u32) -> bool {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    if pid == 0 { return false; }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return false; }
        let (mut buf, mut len, mut code) = ([0u16; 1024], 1024u32, 0u32);
        let named = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0;
        let open = GetExitCodeProcess(h, &mut code) != 0 && code == 259;
        CloseHandle(h);
        let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        named && open && path.rsplit('\\').next().is_some_and(|f| f.starts_with("relay"))
    }
}
#[cfg(not(windows))]
pub fn relay_runs(pid: u32) -> bool {
    if pid == 0 { return false; }
    let out = std::process::Command::new("ps").args(["-o", "comm=", "-p", &pid.to_string()]).output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim().rsplit('/').next().is_some_and(|f| f.to_lowercase().starts_with("relay")))
}
/// Where deleted things go, by its name on this system.
pub const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sess { id: String, title: String, pub dir: String, pub runtime: String, modified: i64, pinned: bool, shell: bool, messages: u64 }

pub struct Open {
    pub sess: Sess,
    term: Entity<TermView>,
    pub chat: Entity<ChatView>,
    card: Entity<Card>,
    files: Entity<Files>,
    pub started: Instant,
    /// the program itself is on screen (the loading animation is over)
    up: bool,
    /// Terminal view: the end of the chat stands in until the agent is on screen
    early: Early,
    text_at: Option<Instant>,
    pub closed: Option<String>,
    /// pasted into the terminal since the chat's picture number `.0`, so not sent yet
    pics: (usize, Vec<String>),
    /// what is written in the terminal and since when, and what of it the message box already has
    draft: (String, Instant),
    taken: String,
    /// the words and the pasted texts of that
    had: (String, Vec<String>),
    typing: Rc<Cell<u32>>,
    _subs: Vec<Subscription>,
}
struct Meter { name: String, reset: String, pct: f32 }

pub struct Relay {
    folders: Vec<(String, Vec<Sess>)>,
    /// the page on screen, and the slide from the one before it
    seen: Option<(String, Mode)>,
    /// for the back and forward buttons of a mouse
    trail: super::trail::Trail<(String, Mode)>,
    swipe: Option<Swipe>,
    /// sessions from top to bottom of the sidebar: a lower one comes in from the right
    listed: Vec<String>,
    pending: Vec<Sess>,
    pub open: HashMap<String, Open>,
    pub active: Option<String>,
    live: HashSet<String>,
    busy: HashSet<String>,
    attention: HashSet<String>,
    /// when a session was first seen: rows keep their place while you work
    order: HashMap<String, i64>,
    /// The order you dragged sessions into, by section.
    placed: HashMap<String, Vec<String>>,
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
    pub composer: Entity<TextareaState>,
    drafts: HashMap<String, String>,
    files: HashMap<String, Vec<String>>,
    rename: Option<(String, Entity<InputState>)>,
    ask: Option<Ask>,
    toast: Option<(SharedString, Instant)>,
    zoom: Option<ImageSource>,
    /// A video shown large over everything.
    watch: Option<Entity<super::player::Player>>,
    /// a pasted text, shown whole
    reading: Option<super::pasted::Open>,
    kit: Option<Kit>,
    kit_q: Entity<InputState>,
    /// "+" is open: its buttons take the place of the model, effort and mode ones
    plus: bool,
    /// when that last changed, and how often: the buttons slide in and out
    plus_at: (u32, Instant),
    /// How far the "+" buttons were, in ms of their movement, when it last turned around.
    plus_from: f32,
    /// The session that was told to take its waiting message now, and when.
    pushed: Option<(String, Instant)>,
    /// the message on its way there must not wait its turn
    push_next: Option<String>,
    /// when you last pressed a key that cancels or takes back a message
    taken_back: Option<Instant>,
    /// Ctrl+X was pressed: the next key belongs to it; and Esc, for a second one
    chord: Option<Instant>,
    esc: Option<Instant>,
    /// what Ctrl+S put aside, per session; and what Ctrl+U, K or W cut last
    aside: HashMap<String, (String, Vec<String>)>,
    killed: String,
    /// what the model, effort and mode buttons say
    values: HashMap<&'static str, String>,
    window: AnyWindowHandle,
    /// The session that is being dragged in the sidebar.
    held: Option<String>,
    /// Where it would land: the group, and before which of its sessions.
    aim: Option<(String, usize)>,
    /// It is over the open chat instead: let go there, it is attached.
    over_chat: bool,
    /// The sessions of each group as they are listed.
    groups: HashMap<String, Vec<String>>,
    /// The project being dragged, the place it would get, and the projects as they are listed.
    held_dir: Option<String>,
    aim_dir: Option<usize>,
    dirs: Vec<String>,
    list_at: ScrollHandle,
    /// How fast the list moves while you drag near its top or bottom.
    edge: f32,
    /// The running agent your next message goes to, and its session.
    pub to: Option<(String, Live)>,
    /// The agent whose own conversation is on screen.
    pub agent_on: Option<super::crew::Seen>,
    /// The command Claude left running whose output is open.
    pub peek: Option<super::peek::Peek>,
    /// The session whose list of agents is being worked right now.
    pub crewing: Option<String>,
    /// Every opening throws them differently.
    plus_seed: u32,
    /// the "+" list a click outside just closed: the same click on its button must not open it again
    kit_shut: Option<(&'static str, Instant)>,
    /// the open choices of a button under the message box, and the ones before them (on their way out)
    drop: Option<Drop>,
    gone: Option<(Drop, Instant)>,
    fold: Fold,
    drops: u32,
    /// what was just picked there, until the session reports it
    picked: HashMap<(String, &'static str), (String, Instant)>,
    side_w: Pixels,
    /// The title bar is held: the next move takes the window along (Mac and Linux; Windows does it by itself).
    bar_held: bool,
    chat_w: f32,
    win_w: Pixels,
    pub win_h: Pixels,
    drag: Option<Drag>,
    loaded: bool,
    power: Value,
    again: Again,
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
struct Drop { what: &'static str, n: u32, /// where the highlight is
    sel: Option<usize>, moves: u32, /// chosen: flashes a moment before the menu closes
    picked: bool }
/// Other choices take their place: the old ones fade this fast.
const DROP_OUT: Duration = Duration::from_millis(140);
fn choices_of(what: &str) -> kit::Choices { match what { "model" => kit::MODELS, "effort" => kit::EFFORTS, "mode" => kit::MODES, _ => &[] } }
/// Which one is in use now.
fn choice_now(what: &str, now: &str) -> Option<usize> { choices_of(what).iter().position(|&(v, label, _)| now.eq_ignore_ascii_case(v) || now.eq_ignore_ascii_case(label) || what == "model" && now.to_lowercase().starts_with(v)) }
/// One page pushing the other out sideways.
struct Swipe { from: Option<(String, Mode)>, /// 1: the new page comes from the right, -1: from the left
    dir: f32, ran: f32, last: Instant }
const SWIPE: f32 = 300.;
impl Swipe {
    /// Time goes on by what was really drawn: a chat that is slow to show for the first time does not eat up the slide.
    fn step(&mut self) -> bool {
        #[cfg(feature = "testing")] log::info!("[swipe] {:.1} ms", self.last.elapsed().as_secs_f32() * 1000.);
        self.ran += (self.last.elapsed().as_secs_f32() * 1000.).min(24.); self.last = Instant::now(); self.ran < SWIPE
    }
    /// How far the new page is still away, in page widths.
    fn away(&self) -> f32 { let t = 1. - (self.ran / SWIPE).clamp(0., 1.); t * t * t }
}
impl Mode {
    /// What is left of the chat, and whether the chat is there.
    fn panes(self) -> (Option<Mode>, bool) { match self { Mode::Chat => (None, true), Mode::Terminal => (Some(Mode::Terminal), false), Mode::Split => (Some(Mode::Terminal), true), Mode::Code => (Some(Mode::Code), true) } }
}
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
pub fn is_rule(l: &str) -> bool {
    let v = l.trim();
    let n = v.chars().filter(|c| *c == '─' || *c == '━').count();
    v.chars().take(3).filter(|c| *c == '─' || *c == '━').count() == 3 && n >= 8.max((v.chars().count() as f32 * 0.6) as usize)
}
/// The line where something dragged in the list would land.
fn drop_line(top: f32) -> AnyElement {
    div().relative().h(px(0.)).child(div().absolute().left(px(2.)).right(px(2.)).top(px(top)).h(px(2.)).rounded(px(1.)).bg(theme::accent())).into_any_element()
}
/// A session being dragged up or down its section. The row itself moves, so nothing hangs on the pointer.
#[derive(Clone)]
struct Carried { id: String, key: String, title: String, grab: Point<Pixels> }
/// A project's heading being dragged: the whole project moves up or down.
#[derive(Clone)]
struct CarriedDir { dir: String, card: Carried }
impl Render for CarriedDir {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { self.card.look(window, cx) }
}
impl Render for Carried {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement { self.look(window, cx) }
}
impl Carried {
    fn look(&self, _: &Window, _: &App) -> impl IntoElement + use<> {
        // below the pointer, so that the line stays in sight
        div().pl(self.grab.x + px(14.)).pt(self.grab.y + px(12.)).child(div().max_w(px(240.)).h(px(28.)).px(px(10.)).flex().items_center().rounded(px(4.)).bg(theme::plate3()).border_1().border_color(theme::line2())
            .font_family(theme::body()).text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(theme::t1()).child(div().min_w_0().truncate().child(self.title.clone())))
    }
}
/// Your own order first to last; sessions that are not in it yet go on top, newest first as they come in.
fn arrange<T>(items: &mut [T], mine: &[String], id: impl Fn(&T) -> &str) {
    items.sort_by_key(|x| mine.iter().position(|m| m == id(x)).map_or(0, |i| i + 1));
}
/// Puts `id` before the one that is at `at` now (at the end: after the last).
fn put_at(ids: &mut Vec<String>, id: &str, at: usize) {
    let was = ids.iter().position(|i| i == id);
    if let Some(a) = was { ids.remove(a); }
    let at = if was.is_some_and(|a| a < at) { at - 1 } else { at };
    ids.insert(at.min(ids.len()), id.into());
}
/// `now` is the new order of what is shown. What was in the old order but isn't shown right now stays behind the one it followed.
fn keep_hidden(mut now: Vec<String>, old: &[String]) -> Vec<String> {
    for (i, m) in old.iter().enumerate() {
        if now.contains(m) { continue; }
        let at = i.checked_sub(1).and_then(|p| now.iter().position(|n| *n == old[p])).map_or(0, |p| p + 1);
        now.insert(at, m.clone());
    }
    now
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
/// Claude's "Switch model?" is on screen; true when its cursor is on "Yes".
pub fn switch_ask(rows: &[String]) -> Option<bool> {
    let at = rows.iter().rposition(|r| r.contains("Switch model?"))?;
    if screen_state(rows) != Screen::Asking { return None; }
    Some(rows[at..].iter().any(|r| r.trim_start().starts_with('❯') && r.contains("Yes")))
}
/// What is typed in the agent's own box: the lines between the last two rules.
pub fn typed_text(rows: &[String]) -> String {
    let r: Vec<usize> = rows.iter().enumerate().filter(|(_, l)| is_rule(l)).map(|(i, _)| i).collect();
    if r.len() < 2 { return String::new(); }
    rows[r[r.len() - 2] + 1..r[r.len() - 1]].iter().map(|l| l.trim().trim_start_matches(['❯', '>', '›']).trim()).collect::<Vec<_>>().join(" ").trim().to_string()
}
/// Puts text in the message box, with the cursor behind it.
fn fill(c: &mut TextareaState, text: impl Into<String>, window: &mut Window, cx: &mut Context<TextareaState>) {
    let text: String = text.into();
    let end = text.len();
    c.set_value(text, window, cx);
    c.set_selected_range(end..end, cx);
}
/// The message box after the terminal's text went from `was` to `is`. `None`: it stays as it is.
fn merged(now: &str, was: &str, is: &str) -> Option<String> {
    if let Some(own) = now.strip_suffix(was).filter(|_| !was.is_empty()) { return Some(if is.is_empty() { own.trim_end_matches('\n').into() } else { format!("{own}{is}") }); }
    if is.is_empty() || now == is { return None; }
    Some(if now.trim().is_empty() { is.into() } else { format!("{}\n{is}", now.trim_end_matches('\n')) })
}
/// While it lives, Relay itself types in the terminal.
struct Typing(Rc<Cell<u32>>);
impl Typing { fn new(c: &Rc<Cell<u32>>) -> Self { c.set(c.get() + 1); Self(c.clone()) } }
impl std::ops::Drop for Typing { fn drop(&mut self) { self.0.set(self.0.get() - 1); } }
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
            placed: HashMap::new(), folders: vec![], seen: None, trail: Default::default(), swipe: None, listed: vec![], pending: vec![], open: HashMap::new(), active: None, live: HashSet::new(), busy: HashSet::new(), attention: HashSet::new(), order: HashMap::new(),
            closed_secs: HashSet::new(), expanded: HashSet::new(), modes: HashMap::new(), mode: Mode::Terminal, meters: vec![], search, hits: HashSet::new(), search_no: 0, update: Value::Null, composer, drafts: HashMap::new(), files: HashMap::new(),
            over_chat: false, rename: None, ask: None, toast: None, zoom: None, watch: None, reading: None, kit: None, kit_q, plus: false, plus_at: (0, Instant::now()), plus_from: 0., pushed: None, push_next: None, taken_back: None, chord: None, esc: None, aside: HashMap::new(), killed: String::new(), values: HashMap::new(), window: window.window_handle(), held: None, aim: None, groups: HashMap::new(), held_dir: None, aim_dir: None, dirs: vec![], list_at: ScrollHandle::new(), edge: 0., to: None, agent_on: None, crewing: None, peek: None, plus_seed: 0, kit_shut: None, drop: None, gone: None, fold: Fold::new(), drops: 0, picked: HashMap::new(), side_w: px(340.), bar_held: false, chat_w: 0.4, win_w: px(1400.), win_h: px(900.), drag: None, loaded: false, power: Value::Null, again: Again::default(), page: None, look: Value::Null, fresh: None, agents: vec![], _subs: subs,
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
                t.placed = serde_json::from_value(p["placed"].clone()).unwrap_or_default();
                if let Some(w) = p["side"].as_f64() { t.side_w = px(w as f32); }
                if let Some(w) = p["chat"].as_f64() { t.chat_w = w as f32; }
                for (k, v) in p["modes"].as_object().into_iter().flatten() { if let Some(m) = mode_of(v.as_str()) { t.modes.insert(k.clone(), m); } }
                cx.notify();
            });
        }).detach();
        let job = ask(cx, "get-setting", vec![json!("nativeLook")]);
        cx.spawn(async move |this, cx| {
            let look = job.await;
            let on = look["reopen"] == "on";
            let _ = this.update(cx, |t, cx| t.set_look(look, cx));
            // the sessions that were running when Relay closed
            let Ok(job) = this.update(cx, |_, cx| ask(cx, "get-setting", vec![json!("nativeRunning")])) else { return };
            let was = job.await;
            let Ok((on_job, unsent)) = this.update(cx, |_, cx| (ask(cx, "rl-running-on", vec![]), ask(cx, "get-setting", vec![json!("nativeUnsent")]))) else { return };
            let (kept, unsent) = (on_job.await, unsent.await);
            let _ = this.update(cx, |t, cx| {
                t.again.kept = kept.as_array().cloned().unwrap_or_default();
                if unsent.is_object() { ask(cx, "set-setting", vec![json!("nativeUnsent"), Value::Null]).detach(); }
                t.again.unsent = unsent;
                t.again.saved = was.clone();
                if on { t.again.left = ids_of(&was["ids"]); t.again.front = was["active"].as_str().map(String::from); }
                t.again.owner = was["pid"].as_u64().unwrap_or(0) as u32;
                t.again.ready = true;
            });
        }).detach();
    }
    fn set_look(&mut self, look: Value, cx: &mut Context<Self>) {
        self.mode = opens_in(&look);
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
            PageEvent::Look(l) => { t.mode = opens_in(l); t.look = l.clone(); }
            PageEvent::Changed => t.load(cx),
            PageEvent::Restart(how) => t.restart_relay(how, cx),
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
        ask(cx, "set-setting", vec![json!("nativeUi"), json!({ "closed": self.closed_secs, "expanded": self.expanded, "side": f32::from(self.side_w), "chat": self.chat_w, "modes": modes, "placed": self.placed })]).detach();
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
            "terminal-data" => if let (Some(o), Some(d)) = (self.open.get(&st(0)), a.get(1).and_then(|d| d.as_str())) { o.term.update(cx, |t, cx| match (a.get(2).and_then(|s| s[0].as_u64()), a.get(2).and_then(|s| s[1].as_u64())) { (Some(c), Some(r)) => t.replay(d, c as usize, r as usize, cx), _ => t.feed(d, cx) }); },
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
                    "in-place" => self.update = json!({ "state": "in-place" }),
                    _ => {}
                }
                if let Some(p) = &self.page { let u = self.update.clone(); p.0.update(cx, |p, cx| { p.update = u; cx.notify(); }); }
                cx.notify();
            }
            "projects-changed" => self.load(cx),
            "rl-shutdown-state" => { self.power = a.into_iter().next().unwrap_or(Value::Null); cx.notify(); }
            "app-quit" => window.remove_window(),
            #[cfg(feature = "testing")]
            "test-restart" => self.restart_relay("rl-restart", cx),
            _ => {}
        }
    }
    fn rekey(&mut self, old: &str, new: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut o) = self.open.remove(old) else { return };
        o.sess.id = new.into();
        o.files.update(cx, |f, cx| f.rekey(new.into(), cx));
        o.term.update(cx, |t, cx| { t.id = new.into(); t.attach(cx); });
        let dir = o.sess.dir.clone();
        let claude = o.sess.runtime == "claude";
        o.chat = cx.new(|cx| { let mut c = ChatView::new(new.into(), dir, cx); c.can_rewind = claude; c });
        o._subs.push(cx.subscribe_in(&o.chat, window, Self::on_chat));
        self.open.insert(new.into(), o);
        for p in self.pending.iter_mut().filter(|p| p.id == old) { p.id = new.into(); }
        for set in [&mut self.live, &mut self.busy, &mut self.attention] { if set.remove(old) { set.insert(new.into()); } }
        if let Some(v) = self.order.remove(old) { self.order.insert(new.into(), v); }
        if let Some(v) = self.modes.remove(old) { self.modes.insert(new.into(), v); }
        if let Some(v) = self.files.remove(old) { self.files.insert(new.into(), v); }
        if self.active.as_deref() == Some(old) { self.active = Some(new.into()); }
        if let Some(v) = self.seen.as_mut().filter(|v| v.0 == old) { v.0 = new.into(); }
        self.trail.each(|v| if v.0 == old { v.0 = new.into(); });
        self.load(cx);
        cx.notify();
    }

    fn tick(&mut self, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        if n % 3 == 0 && self.again.ready && crate::only::asked() { self.come_here(window, cx); }
        self.run_again(n, window, cx);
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
        if n % 2 == 0 { self.mirror(window, cx); }
        // the agent you were writing to is done
        if n % 5 == 0 && self.to.as_ref().is_some_and(|(id, a)| !self.crew(id, cx).iter().any(|l| l.tool == a.tool)) { self.talk_to(None, window, cx); }
        if n % 5 == 0 {
            if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) {
                let working = self.busy.contains(&o.sess.id);
                o.chat.update(cx, |c, cx| { if c.working != working { c.working = working; cx.notify(); } c.poll(cx); if n % 20 == 0 { c.poll_agents(cx); } });
                if let Some(s) = self.agent_on.as_ref().filter(|s| s.id == o.sess.id) { s.chat.update(cx, |c, cx| c.poll(cx)); }
            }
        }
        if self.page.is_none() && self.mode() == Mode::Code { if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) { o.files.clone().update(cx, |f, cx| if n % 20 == 0 || f.empty() { f.refresh(window, cx) }); } }
        if n % if self.live.is_empty() { 300 } else { 30 } == 0 { self.poll_live(cx); }
        if n % 3 == 0 && self.peek.is_some() { self.peek_more(cx); if n % 9 == 0 { redraw = true; } }
        if n % 300 == 0 { redraw = true; } // "5m" ages
        if redraw { cx.notify(); }
    }

    // ---------------------------------------------------------------- sessions
    pub fn find(&self, id: &str) -> Option<Sess> {
        self.folders.iter().flat_map(|f| f.1.iter()).chain(self.pending.iter()).find(|s| s.id == id).cloned().or_else(|| self.open.get(id).map(|o| o.sess.clone()))
    }
    fn state_of(&self, id: &str) -> State {
        if self.attention.contains(id) { State::Needs } else if self.busy.contains(id) { State::Working } else if self.live.contains(id) { State::Live } else { State::Idle }
    }
    pub fn say(&mut self, t: impl Into<SharedString>, cx: &mut Context<Self>) { self.toast = Some((t.into(), Instant::now())); cx.notify(); }
    fn mode(&self) -> Mode {
        if self.active.as_ref().and_then(|a| self.open.get(a)).is_some_and(|o| o.early == Early::Shown) { return Mode::Chat; }
        self.own_mode()
    }
    fn own_mode(&self) -> Mode { self.active.as_ref().and_then(|a| self.modes.get(a)).copied().unwrap_or(self.mode) }

    fn show(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.as_deref() != Some(id) {
            super::player::hush(cx);
            if let Some(old) = self.active.take() { self.drafts.insert(old, self.composer.read(cx).value().to_string()); }
            let draft = self.drafts.remove(id).unwrap_or_default();
            let name = self.find(id).map(|s| agent_label(&s.runtime)).unwrap_or("Claude");
            self.composer.update(cx, |c, cx| { fill(c, draft, window, cx); c.set_placeholder(format!("Message {name}"), window, cx); });
            self.active = Some(id.into());
            (self.plus, self.kit, self.to, self.agent_on) = (false, None, None, None);
            self.peek = None;
            (self.drop, self.gone, self.fold) = (None, None, Fold::new());
            if let Some(o) = self.open.get(id) { o.chat.update(cx, |c, _| c.back()); }
        }
        self.attention.remove(id);
        self.focus_input(window, cx);
        cx.notify();
    }
    /// The buttons at the side of the mouse. Back first closes what is open on top.
    fn walk(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.watch.is_some() || self.zoom.is_some() || self.reading.is_some() || self.ask.is_some() || self.drop.is_some() || self.fresh.is_some() || self.page.is_some();
        if top {
            if !back { return; }
            if self.watch.is_some() { self.unwatch(cx); }
            else if self.zoom.is_some() || self.reading.is_some() || self.ask.is_some() || self.drop.is_some() { (self.zoom, self.reading, self.ask) = (None, None, None); self.close_drop(cx); }
            else if self.fresh.is_some() { self.fresh = None; }
            else if let Some(p) = self.page.as_ref().map(|p| p.0.clone()) { p.update(cx, |p, cx| p.close(cx)); }
            return cx.notify();
        }
        // only what is still open: this never starts a session
        let Some((id, mode)) = self.trail.go(back, |v| self.open.contains_key(&v.0)) else { return };
        if let Some(o) = self.open.get_mut(&id) { o.early = Early::Skip; }
        self.modes.insert(id.clone(), mode);
        self.show(&id, window, cx);
        self.save_prefs(cx);
        self.focus_input(window, cx);
        cx.notify();
    }
    fn focus_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) else { return };
        if matches!(self.mode(), Mode::Chat | Mode::Code) && !o.sess.shell { self.composer.update(cx, |c, cx| c.focus(window, cx)); } else { let f = o.term.read(cx).focus.clone(); window.focus(&f, cx); }
    }
    /// A folder was added in Code: Claude gets it too, with its own command (it asks you first). After a restart it has it from the start.
    fn add_dir(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, o)) = self.active.clone().and_then(|a| self.open.get(&a).map(|o| (a, o))) else { return };
        let (d, home) = (std::path::Path::new(&dir), std::path::Path::new(&o.sess.dir));
        if o.sess.shell || d.starts_with(home) || o.closed.is_some() { return; }
        let free = o.sess.runtime == "claude" && !self.busy.contains(&id) && o.up && screen_state(&o.term.read(cx).screen()) == Screen::Ready;
        if !free || !self.composer.read(cx).value().is_empty() || self.files.get(&id).is_some_and(|f| !f.is_empty()) || self.to.is_some() {
            return self.say("Added. The session can use it after a restart", cx);
        }
        self.composer.update(cx, |c, cx| fill(c, format!("/add-dir {dir}"), window, cx));
        self.submit(window, cx);
    }
    fn mount(&mut self, sess: Sess, window: &mut Window, cx: &mut Context<Self>) {
        let term = cx.new(|cx| { let mut t = TermView::new(sess.id.clone(), cx); t.claude = sess.runtime == "claude"; t.dir = sess.dir.clone(); t });
        let chat = cx.new(|cx| { let mut c = ChatView::new(sess.id.clone(), sess.dir.clone(), cx); c.can_rewind = sess.runtime == "claude"; c });
        let card = cx.new(|cx| Card::new(term.clone(), window, cx));
        let files = cx.new(|cx| Files::new(sess.id.clone(), sess.dir.clone(), window, cx));
        let subs = vec![cx.subscribe_in(&files, window, |t, _, e: &FilesEvent, window, cx| match e {
            FilesEvent::Grow(p) => t.watch(p.clone(), cx),
            FilesEvent::Say(s) => t.say(s.clone(), cx),
            FilesEvent::Folder(d) => t.add_dir(d.clone(), window, cx),
            FilesEvent::Ask(q) => { let old = t.composer.read(cx).value().trim_end().to_string(); t.put(if old.is_empty() { q.clone() } else { format!("{old}\n\n{q}") }, window, cx); }
        }), cx.subscribe_in(&card, window, |t, card, _: &Moved, window, cx| {
            // closed: back to where you type
            if card.read(cx).panel.is_none() && card.read(cx).focus.contains_focused(window, cx) { t.composer.update(cx, |c, cx| c.focus(window, cx)); }
            cx.notify();
        }), cx.subscribe_in(&chat, window, Self::on_chat), cx.subscribe_in(&term, window, |t, _, e: &TermEvent, window, cx| t.on_term(e, window, cx))];
        self.open.insert(sess.id.clone(), Open { sess, term, chat, card, files, started: Instant::now(), up: false, early: Early::Not, text_at: None, closed: None, pics: (0, vec![]), draft: (String::new(), Instant::now()), taken: String::new(), had: Default::default(), typing: Rc::default(), _subs: subs });
    }
    pub fn on_term(&mut self, e: &TermEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e {
            TermEvent::Pasted => self.saw_picture(cx),
            TermEvent::Act(d, p) => self.path_do(*d, p.clone(), window, cx),
            TermEvent::Link(l) => if let Some(n) = picture_no(l) { self.show_picture(n, cx) } else if l.starts_with("http") { ask(cx, "open-external", vec![json!(l)]).detach() } else { self.open_path(l.clone(), window, cx) }
        }
    }
    pub fn on_chat(&mut self, _: &Entity<ChatView>, e: &ChatEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e { ChatEvent::Grow(p) => self.watch(p.clone(), cx), ChatEvent::Open(p) => self.open_path(p.clone(), window, cx), ChatEvent::Act(d, p) => self.path_do(*d, p.clone(), window, cx), ChatEvent::Read(t) => { self.reading = Some(super::pasted::Open::new(t.clone())); cx.notify(); } ChatEvent::Zoom(i) => { self.zoom = Some(i.clone().into()); cx.notify(); } ChatEvent::Agent(tool) => self.see(tool, window, cx), ChatEvent::Rewind(texts, later) => self.rewind(texts.clone(), *later, cx) }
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
    pub fn open_path(&mut self, p: String, window: &mut Window, cx: &mut Context<Self>) {
        let (path, line) = self.full(&p);
        if super::chat::is_image(&path) && std::path::Path::new(&path).is_file() { self.zoom = Some(std::path::PathBuf::from(path).into()); cx.notify(); return; }
        let file = std::path::Path::new(&path).is_file();
        if !file && !std::path::Path::new(&path).is_dir() { return self.say("That file is not there any more", cx); }
        if !file { ask(cx, "open-path", vec![json!(path)]).detach(); return; }
        if self.look["fileOpen"] != "app" && super::player::plays(&path) {
            let p = cx.new(|cx| super::player::Player::new(path, cx));
            p.update(cx, |p, cx| p.toggle(cx));
            return self.watch(p, cx);
        }
        // documents Relay can't show
        if matches!(path.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "pdf" | "doc" | "xls" | "ppt" | "rtf" | "odt" | "ods" | "odp" | "epub") { ask(cx, "rl-open-file", vec![json!(path)]).detach(); return; }
        let Some(a) = self.active.clone().filter(|_| self.look["fileOpen"] != "app") else { ask(cx, "rl-open-file", vec![json!(path)]).detach(); return };
        let Some(o) = self.open.get(&a) else { return };
        o.files.clone().update(cx, |f, cx| f.show(path, line, window, cx));
        self.modes.insert(a, Mode::Code);
        self.save_prefs(cx);
        cx.notify();
    }

    fn watch(&mut self, p: Entity<super::player::Player>, cx: &mut Context<Self>) {
        self.unwatch(cx);
        p.update(cx, |p, cx| { p.big = true; cx.notify(); });
        self.watch = Some(p);
        cx.notify();
    }
    fn unwatch(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.watch.take() { p.update(cx, |p, cx| { p.big = false; p.pause(cx); cx.notify(); }); cx.notify(); }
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
    /// Continues the sessions that were running last time, one after the other, and remembers which ones run now.
    /// The sessions that ran on: they are open again as they were.
    fn take_kept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unsent = self.again.unsent.take();
        for k in std::mem::take(&mut self.again.kept) {
            let g = |x: &str| k[x].as_str().unwrap_or("").to_string();
            let id = g("id");
            self.again.left.retain(|l| *l != id);
            // one that stands there as stopped runs after all
            let seen = self.active.as_ref() == Some(&id);
            if self.open.get(&id).is_some_and(|o| o.closed.is_none()) { continue; }
            self.open.remove(&id);
            let sess = self.find(&id).unwrap_or_else(|| {
                let shell = k["shell"] == true;
                let s = Sess { id: id.clone(), title: if shell { "Terminal" } else { "New session" }.into(), dir: g("dir"), runtime: if g("runtime").is_empty() { "claude".into() } else { g("runtime") }, modified: now_ms(), shell, ..Default::default() };
                self.pending.push(s.clone());
                s
            });
            log::info!("[reopen] {id} ran on");
            self.mount(sess.clone(), window, cx);
            if k["busy"] == true { self.busy.insert(id.clone()); }
            if k["attention"] == true { self.attention.insert(id.clone()); }
            let u = &unsent[&id];
            if u.is_object() {
                self.drafts.insert(id.clone(), u["text"].as_str().unwrap_or("").into());
                self.files.insert(id.clone(), ids_of(&u["files"]));
                if let Some(o) = self.open.get_mut(&id) { o.had = (u["had"].as_str().unwrap_or("").into(), ids_of(&u["pastes"])); }
            }
            self.start(sess, false, Map::new(), cx);
            if seen || self.active.is_none() && self.again.saved["active"] == id.as_str() { self.show(&id, window, cx); }
            cx.notify();
        }
    }
    /// Somebody started Relay again: this one comes to the front, and takes over sessions that were left alone.
    fn come_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        log::info!("[only] started again: to the front");
        if std::env::var_os("RELAY_TEST").is_none() { window.activate_window(); cx.activate(true); }
        let job = ask(cx, "rl-take-back", vec![]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, _| t.again.kept.extend(r.as_array().cloned().unwrap_or_default()));
        }).detach();
    }
    /// Closes and opens Relay (`updater-install`: with the new version); the sessions run on.
    pub fn restart_relay(&mut self, how: &'static str, cx: &mut Context<Self>) {
        let mut unsent = Map::new();
        for (id, o) in self.open.iter().filter(|(_, o)| o.closed.is_none()) {
            let text = if self.active.as_ref() == Some(id) { self.composer.read(cx).value().to_string() } else { self.drafts.get(id).cloned().unwrap_or_default() };
            let files = self.files.get(id).cloned().unwrap_or_default();
            if text.is_empty() && files.is_empty() && o.had.0.is_empty() { continue; }
            unsent.insert(id.clone(), json!({ "text": text, "files": files, "had": o.had.0, "pastes": o.had.1 }));
        }
        let mut now = self.again.saved.clone();
        now["active"] = json!(self.active);
        let jobs = [ask(cx, "set-setting", vec![json!("nativeUnsent"), Value::Object(unsent)]), ask(cx, "set-setting", vec![json!("nativeRunning"), now])];
        self.say("Restarting. Your sessions keep running", cx);
        cx.spawn(async move |this, cx| {
            for j in jobs { j.await; }
            let Ok(job) = this.update(cx, |_, cx| ask(cx, how, vec![])) else { return };
            let r = job.await;
            if let Some(e) = r["error"].as_str().map(String::from) { let _ = this.update(cx, |t, cx| t.say(e, cx)); }
        }).detach();
    }
    fn run_again(&mut self, n: u32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.again.ready || !self.loaded || n % 5 != 0 { return; }
        self.take_kept(window, cx);
        if !self.again.left.is_empty() && self.again.next.is_none_or(|at| at <= Instant::now()) {
            // the Relay that ran them can still be closing; if it stays open they are its sessions
            if self.again.owner != std::process::id() && relay_runs(self.again.owner) {
                self.again.waited += 1;
                self.again.next = Some(Instant::now() + Duration::from_secs(1));
                if self.again.waited > 15 { log::info!("[reopen] another Relay is still open, nothing continued"); self.again.left.clear(); }
                return;
            }
            // the one you were looking at comes first
            let at = self.again.left.iter().position(|i| Some(i) == self.again.front.as_ref()).unwrap_or(0);
            let id = self.again.left.remove(at);
            if let Some(sess) = self.find(&id).filter(|s| !s.shell && !self.open.contains_key(&s.id)) {
                log::info!("[reopen] {id}");
                let mode = mode_opts(self.again.saved["modes"][&id].as_str());
                self.mount(sess.clone(), window, cx);
                if self.active.is_none() && self.again.front.as_deref() == Some(&id) { self.show(&id, window, cx); }
                self.start(sess, false, mode, cx);
                self.again.next = Some(Instant::now() + Duration::from_millis(1500));
                cx.notify();
            }
        }
        let mut ids: Vec<String> = self.open.values().filter(|o| o.closed.is_none() && !o.sess.shell).map(|o| o.sess.id.clone()).chain(self.again.left.iter().cloned()).collect();
        ids.sort(); ids.dedup();
        // Claude forgets the mode it was in when it continues a chat
        let modes: Map<String, Value> = ids.iter().filter_map(|i| {
            let rows = self.open.get(i).filter(|o| o.sess.runtime == "claude").map(|o| o.term.read(cx).screen()).unwrap_or_default();
            // a menu can cover it for a while; at the message box it is there, or there is none
            let old = || self.again.saved["modes"].get(i).filter(|_| screen_state(&rows) != Screen::Ready).cloned();
            Some((i.clone(), kit::mode(&rows).map(|m| json!(m)).or_else(old)?))
        }).collect();
        let now = json!({ "ids": ids, "modes": modes, "active": self.active, "pid": std::process::id() });
        if now == self.again.saved { self.again.changed = None; return; }
        // a second Relay without sessions leaves the first one's list alone
        if ids.is_empty() && self.again.owner != std::process::id() && relay_runs(self.again.owner) { return; }
        // sessions that end because Windows is closing everything are not taken off the list
        let fewer = ids_of(&self.again.saved["ids"]).iter().any(|i| !ids.contains(i));
        if fewer && self.again.changed.get_or_insert_with(Instant::now).elapsed() < Duration::from_secs(4) { return; }
        self.again.changed = None;
        self.again.saved = now.clone();
        ask(cx, "set-setting", vec![json!("nativeRunning"), now]).detach();
    }
    /// Starts the agent (or continues its chat) with the same defaults as Settings.
    fn start(&mut self, sess: Sess, fresh: bool, extra: Map<String, Value>, cx: &mut Context<Self>) {
        let (id, dir) = (sess.id.clone(), sess.dir.clone());
        let eff = ask(cx, "get-effective-settings", vec![json!(dir)]);
        let more = ask(cx, "get-setting", vec![json!("codeExtra")]);
        cx.spawn(async move |this, cx| {
            let mut opts = match eff.await { Value::Object(o) => o, _ => Map::new() };
            // the folders you added in Code
            let mut dirs: Vec<String> = opts.get("addDirs").and_then(|d| d.as_str()).filter(|d| !d.is_empty()).map(String::from).into_iter().collect();
            dirs.extend(more.await[&id].as_array().into_iter().flatten().filter_map(|d| d.as_str()).filter(|d| !d.contains(',') && std::path::Path::new(d).is_dir() && !std::path::Path::new(d).starts_with(&dir)).map(String::from));
            if !dirs.is_empty() { opts.insert("addDirs".into(), json!(dirs.join(","))); }
            opts.insert("runtime".into(), json!(sess.runtime));
            let review = opts.get("reviewEdits").is_some_and(|v| v == "on");
            opts.insert("mcpEmulation".into(), json!(review));
            opts.extend(extra);
            let Ok(job) = this.update(cx, |_, cx| ask(cx, "open-terminal", vec![json!(id), json!(dir), json!(fresh), Value::Object(opts)])) else { return };
            let mut r = job.await;
            // it runs, but not here: if nobody has it, it is ours again
            if r["error"].as_str().is_some_and(|e| e.ends_with("already open")) {
                let Ok(job) = this.update(cx, |_, cx| ask(cx, "rl-take-back", vec![])) else { return };
                let kept = job.await;
                if let Some(k) = kept.as_array().into_iter().flatten().find(|k| k["id"] == id.as_str()).cloned() {
                    log::info!("[reopen] {id} was still running");
                    let _ = this.update(cx, |t, _| { if let Some(o) = t.open.get_mut(&id) { o.closed = Some(String::new()); } t.again.kept.push(k); });
                    return;
                }
                r = json!({ "error": "It is open in another Relay window. Go on with it there, or close that window first." });
            }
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
        let mode = mode_opts(self.open.get(&id).filter(|o| o.sess.runtime == "claude").and_then(|o| kit::mode(&o.term.read(cx).screen())));
        self.stop_then(vec![id], window, cx, move |t, ok, window, cx| {
            if !ok { return t.say("It did not stop. Try again", cx); }
            let Some(sess) = t.find(&i) else { return };
            t.open.remove(&i);
            t.mount(sess.clone(), window, cx);
            t.show(&i, window, cx);
            t.start(sess, false, mode, cx);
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
                    t.say(if n == 1 { format!("Session moved to the {BIN}") } else { format!("{n} sessions moved to the {BIN}") }, cx);
                });
            }).detach();
        });
    }
    fn forget(&mut self, id: &str) {
        self.open.remove(id); self.modes.remove(id); self.drafts.remove(id); self.files.remove(id); self.aside.remove(id);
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
    /// Text you wrote in the terminal without sending it is in the message box too.
    fn mirror(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.mode() != Mode::Terminal;
        let Some(id) = self.active.clone().filter(|id| self.crewing.as_ref() != Some(id) && self.to.is_none()) else { return };
        let Some(o) = self.open.get_mut(&id).filter(|o| o.up && o.closed.is_none() && o.sess.runtime == "claude" && o.typing.get() == 0) else { return };
        let Some(d) = o.term.read(cx).draft() else { return };
        if d != o.draft.0 { o.draft = (d, Instant::now()); return; }
        // settled: not while a key or one of Relay's own commands is still coming in
        if o.draft.1.elapsed() < Duration::from_millis(400) { return; }
        // "Rewind" closed: with your message back in the box, the conversation went back to before it
        let undo = { let c = o.card.read(cx); c.undo.clone().filter(|_| c.panel.is_none() && !c.quiet()).map(|u| (u, c.later)) };
        if let Some(((row, at), later)) = undo {
            let back = !d.is_empty() && !row.starts_with("Summarize");
            if back { let text = super::pasted::resolve(&d, &o.term.read(cx).pastes).map_or(d.clone(), |r| r.0); o.chat.update(cx, |c, cx| c.rewound(&text, later, cx)); }
            if back || at.elapsed() > Duration::from_secs(4) { o.card.update(cx, |c, _| c.undo = None); }
        }
        if !d.is_empty() {
            let t = o.term.read(cx);
            if kit::status(&t.screen()).is_none() { if let Some((text, _)) = super::pasted::resolve(&d, &t.pastes) { o.chat.update(cx, |c, cx| c.cancelled(&text, cx)); } }
        }
        if !shown || d == o.taken { return; }
        // with a picture, or a paste from before Relay was opened, it stays in the terminal
        let (text, pastes) = match super::pasted::resolve(&d, &o.term.read(cx).pastes) { Some(x) => { o.taken = d; x } None => { o.taken.clear(); Default::default() } };
        let was = std::mem::replace(&mut o.had, (text.clone(), pastes.clone()));
        if was.1 != pastes {
            let l = self.files.entry(id).or_default();
            l.retain(|f| !was.1.contains(f));
            l.extend(pastes);
            cx.notify();
        }
        if let Some(v) = merged(&self.composer.read(cx).value(), &was.0, &text) { self.composer.update(cx, |c, cx| { fill(c, v, window, cx); }); cx.notify(); }
    }
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drop(cx);
        let Some(id) = self.active.clone() else { return };
        let Some(o) = self.open.get(&id).filter(|o| o.closed.is_none()) else { return };
        let text = self.composer.read(cx).value().to_string();
        let body = text.trim_end_matches('\n').to_string();
        let files = self.files.get(&id).cloned().unwrap_or_default();
        if o.card.read(cx).quiet() { return self.say("One moment, Relay is still changing something", cx); }
        if o.card.read(cx).panel.as_ref().is_some_and(|p| !p.side) || o.up && screen_state(&o.term.read(cx).screen()) == Screen::Asking {
            if body.trim().is_empty() { return send("terminal-input", vec![json!(id), json!("\r")]); }
            return self.say("Finish or close the open panel first", cx);
        }
        if body.trim().is_empty() && !text.is_empty() { self.composer.update(cx, |c, cx| c.set_value("", window, cx)); }
        // you emptied the box here: Enter must not send what is still in the terminal
        if body.trim().is_empty() && files.is_empty() && !o.taken.is_empty() && o.term.read(cx).draft().as_ref() == Some(&o.taken) { return; }
        if body.trim().is_empty() && files.is_empty() { return send("terminal-input", vec![json!(id), json!("\r")]); }
        if let Some((_, a)) = self.to.clone().filter(|t| t.0 == id) {
            if !files.is_empty() { return self.say("Agents can only get text. Remove the files first.", cx); }
            self.composer.update(cx, |c, cx| c.set_value("", window, cx));
            if self.crewing.is_none() { if let Some(s) = self.agent_on.as_ref().filter(|s| s.tool == a.tool) { s.chat.update(cx, |c, cx| c.sent(body.clone(), vec![], vec![], cx)); } }
            return self.crew_do(id, Some(a), CrewDo::Say(body), window, cx);
        }
        // the agent on screen is done, so this is for Claude: show it where it goes
        if self.agent_on.is_some() { self.see_main(window, cx); }
        let Some(o) = self.open.get(&id) else { return };
        self.files.remove(&id);
        self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        let pastes = files.iter().filter_map(|f| super::pasted::text_of(f)).map(|t| t.to_string().into()).collect();
        let real = files.iter().filter(|f| super::pasted::text_of(f).is_none()).cloned().collect();
        o.chat.update(cx, |c, cx| c.sent(body.clone(), pastes, real, cx));
        o.term.update(cx, |t, cx| t.scroll_to_bottom(cx));
        let (typing, taken) = (Typing::new(&o.typing), o.taken.clone());
        cx.spawn_in(window, async move |this, cx| {
            let _typing = typing;
            let wait = |ms| cx.background_executor().timer(Duration::from_millis(ms));
            let screen = |cx: &mut AsyncWindowContext| this.read_with(cx, |t, cx| t.open.get(&id).filter(|o| o.closed.is_none()).map(|o| o.term.read(cx).screen())).ok().flatten();
            // ready twice in a row: the screen has settled
            let (mut seen, mut ok) = (0, false);
            for _ in 0..480 {
                let Some(rows) = screen(&mut cx.clone()) else { break };
                if screen_state(&rows) == Screen::Ready && this.read_with(cx, |t, _| t.crewing.as_ref() != Some(&id)).unwrap_or(true) { seen += 1; if seen == 2 { ok = true; break; } } else { seen = 0; }
                wait(250).await;
            }
            if !ok {
                let _ = this.update_in(&mut cx.clone(), |t, window, cx| {
                    if let Some(o) = t.open.get(&id) { o.chat.update(cx, |c, cx| c.unsent(cx)); }
                    if t.files.get(&id).is_none_or(|l| l.is_empty()) { t.files.insert(id.clone(), files.clone()); }
                    if t.active.as_ref() == Some(&id) && t.composer.read(cx).value().is_empty() { t.composer.update(cx, |c, cx| fill(c, text.clone(), window, cx)); }
                    t.say("The message was not sent", cx);
                });
                return;
            }
            // with an agent open in the terminal it would go to that agent
            Hand { id: id.clone(), this: this.clone(), cx: (**cx).clone() }.home().await;
            let put = |s: String| send("terminal-input", vec![json!(id), json!(s)]);
            // what the message box took over from the terminal goes out from here: not twice
            let draft = |cx: &mut AsyncWindowContext| this.read_with(cx, |t, cx| t.open.get(&id).and_then(|o| o.term.read(cx).draft())).ok().flatten().unwrap_or_default();
            if !taken.is_empty() && draft(&mut cx.clone()) == taken {
                let (mut left, mut same) = (taken.clone(), 0);
                while !left.is_empty() && same < 12 {
                    // to the start of the line, to its end; and out of "!"
                    for k in if left == "!" { &["\x7f"][..] } else { &["\x15", "\x0b"][..] } { put(k.to_string()); wait(25).await; }
                    let now = draft(&mut cx.clone());
                    same = if now == left { same + 1 } else { 0 };
                    left = now;
                }
                let _ = this.update(&mut cx.clone(), |t, _| if let Some(o) = t.open.get_mut(&id) { o.taken.clear(); o.had = Default::default(); });
            }
            // each file goes in as its own paste of its path; line breaks inside a paste don't send
            let paste = |v: &str| format!("\x1b[200~{}\x1b[201~", v.replace("\x1b[201~", "").replace('\n', "\r"));
            let gap = if files.is_empty() { 150 } else { 350 };
            // attached sessions as they are now, not as they were when you dropped them here
            for f in &files {
                let Some((from, _)) = crate::m_transcript::share::of(f) else { continue };
                if let Ok(job) = this.update(&mut cx.clone(), |_, cx| ask(cx, "rl-share-session", vec![json!(from), json!(f)])) { job.await; }
            }
            for f in &files {
                let t = super::pasted::text_of(f).unwrap_or(f);
                put(paste(t)); wait(gap + (t.len() as u64 / 100).min(2500)).await; put(" ".into()); wait(gap).await;
            }
            // your own words as such: a long message in one go would be put down as pasted text
            let parts = super::pasted::parts(&body);
            if parts.len() > 200 { put(paste(&body)); } else if parts.len() > 1 { for p in &parts { put(paste(p)); wait(20).await; } } else if !body.is_empty() { put(body.clone()); }
            if !body.is_empty() { wait(gap).await; }
            put("\r".into());
            // Enter can be swallowed while a long paste settles: look, and press it again if the text is still there
            // (unless you cancelled it: then it is back in the box because you wanted that)
            let entered = Instant::now();
            let probe: String = squash(body.lines().next().unwrap_or("")).chars().take(24).collect();
            for _ in 0..6 {
                for _ in 0..13 {
                    wait(100).await;
                    if this.read_with(cx, |t, _| t.taken_back.is_some_and(|at| at > entered)).unwrap_or(true) { return; }
                }
                let Some(rows) = screen(&mut cx.clone()) else { return };
                if screen_state(&rows) != Screen::Ready { continue; }
                let now = typed_text(&rows);
                let stuck = (!probe.is_empty() && squash(&now).contains(&probe)) || now.contains("[Pasted text") || now.contains("[Image");
                if !stuck {
                    // Ctrl+Enter: not only in the queue, but now
                    let _ = this.update(&mut cx.clone(), |t, cx| if t.push_next.as_ref() == Some(&id) {
                        t.push_next = None;
                        if t.active.as_ref() == Some(&id) && t.can_send_now(cx) { t.send_now(cx); }
                    });
                    return;
                }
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
    /// The chat of another session goes along with the message, as a file the agent can read.
    fn attach_session(&mut self, c: &Carried, cx: &mut Context<Self>) {
        (self.held, self.aim, self.over_chat) = (None, None, false);
        cx.notify();
        let Some(to) = self.active.clone().filter(|_| self.cant_attach(&c.id).is_none()) else { return };
        let job = ask(cx, "rl-share-session", vec![json!(c.id), json!("")]);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                let Some(p) = r["path"].as_str().map(String::from) else { return t.say(r["error"].as_str().unwrap_or("The session could not be attached").to_string(), cx) };
                // without a message box in sight it goes where you write: into the terminal
                let shown = t.active.as_ref() == Some(&to);
                if let Some(o) = t.open.get(&to).filter(|o| shown && !t.mode().panes().1 && o.up && o.closed.is_none()) {
                    if screen_state(&o.term.read(cx).screen()) != Screen::Ready { return t.say("Finish or close the open panel first", cx); }
                    o.term.update(cx, |x, _| x.paste(&format!("{p} ")));
                    return;
                }
                let l = t.files.entry(to.clone()).or_default();
                if l.len() < 12 && !l.contains(&p) { l.push(p); }
                cx.notify();
            });
        }).detach();
    }
    /// Why the session that is dragged can't be attached to the open one.
    fn cant_attach(&self, id: &str) -> Option<&'static str> {
        let shell = |id: &str| self.find(id).is_some_and(|s| s.shell);
        if self.active.as_deref() == Some(id) { Some("This is the chat you are in") } else if shell(id) { Some("A terminal has no chat to attach") }
        else if self.active.as_deref().is_some_and(shell) { Some("Sessions can only be attached to a chat") } else { None }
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
        // Enter belongs to the message again
        self.close_drop(cx);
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
        self.kit = None;
        if self.drop.is_some_and(|d| d.what == what) { self.close_drop(cx); return cx.notify(); }
        self.set_plus(false, cx);
        // still folding in: it turns around
        let back = self.drop.is_none() && self.fold.moving() && self.gone.is_some_and(|g| g.0.what == what);
        self.gone = self.drop.take().map(|d| (d, Instant::now()));
        self.fold.set(true, !back);
        self.drops += 1;
        self.drop = Some(Drop { what, n: self.drops, sel: choice_now(what, now), moves: 0, picked: false });
        cx.notify();
    }
    fn close_drop(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drop.take() else { return };
        self.gone = Some((d, Instant::now()));
        self.fold.set(false, false);
        cx.notify();
        let len = self.fold.len();
        cx.spawn(async move |this, cx| { cx.background_executor().timer(len).await; let _ = this.update(cx, |_, cx| cx.notify()); }).detach();
    }
    fn point(&mut self, to: Option<usize>, cx: &mut Context<Self>) {
        let Some(d) = self.drop.as_mut().filter(|d| d.sel != to && !d.picked) else { return };
        (d.sel, d.moves) = (to, d.moves + 1);
        cx.notify();
    }
    /// Shows the choice for a moment, folds the box in, then switches.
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
        let new = |of: fn((Option<String>, Option<String>)) -> Option<String>| if t.model.as_deref().is_none_or(str::is_empty) { of(kit::first_choice(&self.rows(&id, cx))) } else { None };
        match what { "model" => t.model.as_deref().filter(|m| !m.is_empty()).map(model_name).or_else(|| new(|f| f.0)), "effort" => t.effort.clone().or_else(|| new(|f| f.1)), "mode" => kit::mode(&self.rows(&id, cx)).map(String::from), _ => None }
    }
    /// How long the "+" buttons still move from where they last turned around.
    fn plus_len(&self) -> Duration { Duration::from_millis(1 + if self.plus { bricks::ALL - self.plus_from } else { self.plus_from / bricks::BACK } as u64) }
    fn set_plus(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.plus == on { return; }
        self.plus_from = bricks::clock(self.plus, self.plus_from, self.plus_at.1.elapsed().as_secs_f32() / self.plus_len().as_secs_f32());
        if on && self.plus_from <= 0. { self.plus_seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.subsec_nanos() / 100); }
        self.plus = on;
        self.plus_at = (self.plus_at.0 + 1, Instant::now());
        cx.notify();
        // once they are back in, they are gone
        if !on { let len = self.plus_len(); cx.spawn(async move |this, cx| { cx.background_executor().timer(len).await; let _ = this.update(cx, |_, cx| cx.notify()); }).detach(); }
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
        self.composer.update(cx, |c, cx| { fill(c, text, window, cx); c.focus(window, cx); });
    }
    pub fn asks(&self, id: &str, cx: &App) -> bool { screen_state(&self.rows(id, cx)) == Screen::Asking }
    pub fn rows(&self, id: &str, cx: &App) -> Vec<String> { self.open.get(id).map(|o| o.term.read(cx).screen()).unwrap_or_default() }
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
        // Relay has asked already: Claude's own "Switch model?" is answered for you and not shown again
        let card = self.open.get(&id).filter(|_| what == "model").map(|o| (o.card.clone(), Typing::new(&o.typing)));
        if card.as_ref().is_some_and(|c| c.0.read(cx).quiet()) { return; }
        if let Some((c, _)) = &card { c.update(cx, |c, cx| c.set_quiet(true, cx)); }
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
                put("\r");
                if what == "model" {
                    let mut answered = false;
                    for _ in 0..25 {
                        wait(100).await;
                        match switch_ask(&rows(cx)) {
                            Some(true) if !answered => { answered = true; wait(150).await; put("\r"); }
                            None if answered => break,
                            _ => {}
                        }
                    }
                    // not answered after all: the card comes back and you decide
                    if switch_ask(&rows(cx)).is_some() { said = Some("Claude is still asking about the switch".into()); }
                } else { wait(1100).await; }
            }
            let _ = this.update(cx, |t, cx| {
                if let Some((c, _)) = &card { c.update(cx, |c, cx| c.set_quiet(false, cx)); }
                if said.is_none() && what != "mode" { t.picked.insert((id.clone(), what), (label.to_string(), Instant::now())); }
                t.say(said.unwrap_or(format!("{}: {label}", what[..1].to_uppercase() + &what[1..])), cx);
            });
        }).detach();
    }
    /// Opens Claude's own "Rewind" at one of your messages. What to restore is for you to choose, in its card.
    fn rewind(&mut self, texts: Vec<String>, later: usize, cx: &mut Context<Self>) {
        let Some((id, o)) = self.active.as_ref().and_then(|a| self.open.get(a).map(|o| (a.clone(), o))) else { return };
        if o.closed.is_some() || !o.up { return self.say("Continue the session first", cx); }
        if o.card.read(cx).quiet() { return; }
        let rows = o.term.read(cx).screen();
        if o.card.read(cx).panel.is_some() || screen_state(&rows) == Screen::Asking { return self.say("Finish or close the open panel first", cx); }
        if kit::status(&rows).is_some() || screen_state(&rows) != Screen::Ready { return self.say("Wait until Claude is done", cx); }
        // the command would mix with it
        if o.term.read(cx).draft().is_some_and(|d| !d.trim().is_empty()) { return self.say("Send or clear what is in the message box first", cx); }
        let (term, card, typing) = (o.term.clone(), o.card.clone(), Typing::new(&o.typing));
        card.update(cx, |c, cx| c.set_quiet(true, cx));
        cx.spawn(async move |this, cx| {
            let _typing = typing;
            let wait = |ms| cx.background_executor().timer(Duration::from_millis(ms));
            let put = |s: &str| send("terminal-input", vec![json!(id), json!(s)]);
            let look = |cx: &AsyncApp| term.read_with(cx, |t, _| super::panel::parse(&t.styled(0)).as_ref().and_then(stage));
            Hand { id: id.clone(), this: this.clone(), cx: cx.clone() }.home().await;
            put("/rewind"); wait(250).await;
            put("\r");
            let (mut find, mut ok, mut lost) = (Search::new(texts, later), false, 0);
            while lost < 80 {
                wait(25).await;
                let Some(Stage::List { at, above, seen }) = look(cx) else { lost += 1; continue };
                let (key, n) = match find.step(at, above, &seen) { Step::Up(n) => ("\x1b[A", n), Step::Down(n) => ("\x1b[B", n), Step::Here => { ok = true; break; } Step::Gone => break };
                let goal = if key == "\x1b[A" { at + n } else { at - n };
                for _ in 0..n { put(key); wait(12).await; }
                let mut there = false;
                for _ in 0..60 { wait(25).await; if matches!(look(cx), Some(Stage::List { at, .. }) if at == goal) { there = true; break; } }
                if !there { lost += 27; }
            }
            if ok {
                card.update(&mut cx.clone(), |c, _| c.later = later);
                put("\r");
                for _ in 0..60 { wait(25).await; if matches!(look(cx), Some(Stage::What(_))) { break; } }
            }
            card.update(cx, |c, cx| c.set_quiet(false, cx));
            let open = look(cx).is_some();
            let _ = this.update(cx, |t, cx| if !open { t.say("Claude's rewind did not open", cx) } else if !ok { t.say("Pick the message to go back to", cx) });
        }).detach();
    }
    fn keystroke(&mut self, k: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if ["escape", "up"].contains(&k.key.as_str()) || k.key == "c" && k.modifiers.control { self.taken_back = Some(Instant::now()); self.push_next = None; }
        let (in_box, in_search) = (self.composer.read(cx).focus_handle(cx).is_focused(window), self.kit_q.read(cx).focus_handle(cx).is_focused(window));
        if let Some(p) = self.watch.clone() {
            match k.key.as_str() { "escape" => self.unwatch(cx), "space" => p.update(cx, |p, cx| p.toggle(cx)), _ => {} }
            return cx.stop_propagation();
        }
        if k.key == "escape" && (self.zoom.is_some() || self.reading.is_some() || self.ask.is_some() || self.drop.is_some()) { self.zoom = None; self.reading = None; self.ask = None; self.close_drop(cx); cx.notify(); cx.stop_propagation(); return; }
        // a question is open: Enter says yes (what stops or deletes something needs a click), and nothing goes to what is behind it
        if let Some(a) = &self.ask {
            if k.key == "enter" && !a.danger { if let Some(f) = self.ask.take().and_then(|mut a| a.run.take()) { f(self, window, cx); } cx.notify(); }
            return cx.stop_propagation();
        }
        if let Some(p) = self.peek.as_ref().map(|p| p.term.clone()).filter(|p| p.read(cx).focus.is_focused(window)) {
            if k.key == "escape" { self.peek_turn(Some(false), window, cx); return cx.stop_propagation(); }
            if k.key == "c" && (k.modifiers.control || k.modifiers.platform) { p.update(cx, |t, cx| t.press(k, cx)); return cx.stop_propagation(); }
        }
        // wherever the cursor is, as long as the button for it is on the screen
        let bare = self.page.is_none() && self.fresh.is_none() && self.ask.is_none() && self.zoom.is_none() && self.reading.is_none() && self.mode() != Mode::Terminal;
        // Claude's own key for it: what is queued goes now, and what is in the box with it
        if k.modifiers.control && bare && k.key == "enter" && !k.modifiers.shift && self.is_claude() && (self.push(in_box, window, cx) || in_box) { return cx.stop_propagation(); }
        // the window would take these for itself (next button, copy)
        if k.key == "tab" && !k.modifiers.control && !k.modifiers.alt || k.key == "c" && (k.modifiers.control || k.modifiers.platform) {
            if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)).filter(|_| self.page.is_none()) {
                if o.term.read(cx).focus.is_focused(window) { o.term.clone().update(cx, |t, cx| t.press(k, cx)); return cx.stop_propagation(); }
                if k.key == "tab" && o.card.read(cx).focus.is_focused(window) { o.card.clone().update(cx, |c, cx| c.stroke(k, window, cx)); return cx.stop_propagation(); }
            }
        }
        if let Some(d) = self.drop.filter(|d| !d.picked && self.ask.is_none() && self.page.is_none() && (d.what != "context")) {
            let n = choices_of(d.what).len();
            let to = match (k.key.as_str(), d.sel) { ("down", None) => Some(0), ("down", Some(i)) => Some((i + 1) % n), ("up", i) => Some((i.unwrap_or(0) + n - 1) % n), _ => None };
            if to.is_some() { self.point(to, cx); return cx.stop_propagation(); }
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
        if in_box && !k.modifiers.modified() && self.composer.read(cx).value().is_empty() && self.crew_key(&k.key, window, cx) { return cx.stop_propagation(); }
        if in_box { self.composer_key(k, window, cx); }
    }
    /// Hands Claude the messages that wait for their turn right now, with Claude Code's own keys for it (Ctrl+X Ctrl+S).
    fn send_now(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        if self.pushing(&id) { return; }
        self.pushed = Some((id.clone(), Instant::now()));
        cx.notify();
        log::info!("[send now] {}", id.chars().take(8).collect::<String>());
        cx.spawn(async move |_, cx| {
            // apart, or they would arrive as pasted text
            send("terminal-input", vec![json!(id), json!("\x18")]);
            cx.background_executor().timer(Duration::from_millis(80)).await;
            send("terminal-input", vec![json!(id), json!("\x13")]);
        }).detach();
    }
    fn is_claude(&self) -> bool { self.active.as_ref().and_then(|a| self.open.get(a)).is_some_and(|o| o.sess.runtime == "claude") }
    /// Sends what is queued now, and what is in the box with it.
    fn push(&mut self, in_box: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let written = in_box && (!self.composer.read(cx).value().trim().is_empty() || self.active.as_ref().and_then(|a| self.files.get(a)).is_some_and(|f| !f.is_empty()));
        if written { self.kit = None; self.push_next = self.active.clone().filter(|a| self.busy.contains(a)); self.submit(window, cx); }
        else if self.can_send_now(cx) { self.send_now(cx); } else { return false; }
        true
    }
    /// Claude's own keys that the text box does not have. True: it was one.
    fn claude_key(&mut self, id: &str, e: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (k, m) = (e.key.as_str(), e.modifiers);
        let screen = self.open.get(id).map(|o| o.term.read(cx).screen()).unwrap_or_default();
        let answer = |cx: &mut Context<Self>| Self::tell(id.to_string(), screen.clone(), cx);
        let raw = |b: &[&str]| for b in b { send("terminal-input", vec![json!(id), json!(b)]); };
        let (ctrl, alt) = (m.control && !m.alt, m.alt && !m.control);
        let (text, sel) = { let c = self.composer.read(cx); (c.value().to_string(), c.selected_range()) };
        // the second key after Ctrl+X
        if self.chord.take().is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
            match k {
                "s" if ctrl => { self.push(true, window, cx); }
                "enter" => self.submit(window, cx),
                "e" if ctrl => self.in_editor(cx),
                "b" if ctrl => raw(&["\x02"]),
                // stop all agents; change the effort; answers to Claude's own questions
                "k" | "r" if ctrl => { raw(&["\x18", if k == "k" { "\x0b" } else { "\x12" }]); answer(cx); }
                "=" | "-" | "_" | "r" | "y" | "o" => { raw(&["\x18", if k == "_" { "-" } else { k }]); answer(cx); }
                _ => {}
            }
            return true;
        }
        if k == "escape" {
            // twice: empties the box
            if !text.is_empty() && self.esc.take().is_some_and(|t| t.elapsed() < Duration::from_millis(800)) { self.put_aside(id, text, window, cx); return true; }
            self.esc = Some(Instant::now());
            return false;
        }
        if ctrl && k == "x" && sel.is_empty() { self.chord = Some(Instant::now()); return true; }
        if ctrl && k == "s" {
            if !text.is_empty() || self.files.get(id).is_some_and(|f| !f.is_empty()) { self.put_aside(id, text, window, cx); self.say("Put aside. Ctrl+S brings it back", cx); }
            else if let Some((t, f)) = self.aside.remove(id) { self.files.insert(id.into(), f); self.composer.update(cx, |c, cx| fill(c, t, window, cx)); cx.notify(); }
            return true;
        }
        if ctrl && k == "g" { self.in_editor(cx); return true; }
        if ctrl && k == "j" { self.composer.update(cx, |c, cx| c.replace("\n", window, cx)); return true; }
        if ctrl && (k == "_" || k == "-" && m.shift) { window.dispatch_action(Box::new(gpui_component::input::Undo), cx); return true; }
        if ctrl && k == "y" && !self.killed.is_empty() { let t = self.killed.clone(); self.composer.update(cx, |c, cx| c.replace(t, window, cx)); return true; }
        if ctrl && (k == "l" || k == "]" || k == "d" && text.is_empty()) { raw(&[match k { "l" => "\x0c", "]" => "\x1d", _ => "\x04" }]); answer(cx); return true; }
        if ctrl && k == "t" { raw(&["\x14"]); answer(cx); return true; }
        // the search through your old prompts and the detailed view are only in the terminal
        if ctrl && (k == "r" || k == "o") {
            if self.mode() != Mode::Split { self.modes.insert(id.into(), Mode::Terminal); self.save_prefs(cx); }
            raw(&[if k == "r" { "\x12" } else { "\x0f" }]);
            if let Some(o) = self.open.get_mut(id) { o.early = Early::Skip; let f = o.term.read(cx).focus.clone(); window.focus(&f, cx); }
            cx.notify();
            return true;
        }
        if alt && k == "p" { let now = self.values.get("model").cloned().unwrap_or_default(); self.open_drop("model", &now, cx); return true; }
        if alt && !m.shift && ["o", "t", "w"].contains(&k) { raw(&[&format!("\x1b{k}")]); answer(cx); return true; }
        if text.is_empty() && m.shift && !m.control && !m.alt && (k == "up" || k == "down") { raw(&[if k == "up" { "\x1b[1;2A" } else { "\x1b[1;2B" }]); answer(cx); return true; }
        if text.is_empty() && ctrl && (k == "p" || k == "n") { raw(&[if k == "p" { "\x1b[A" } else { "\x1b[B" }]); return true; }
        let at = self.composer.read(cx).cursor();
        match super::keys::edit(k, &m, &text, at) {
            Some(super::keys::Edit::Move(to)) => self.composer.update(cx, |c, cx| c.set_selected_range(to..to, cx)),
            Some(super::keys::Edit::Kill(r)) => {
                let r = if sel.is_empty() { r } else { sel };
                if !r.is_empty() { self.killed = text[r.clone()].into(); self.composer.update(cx, |c, cx| { c.set_selected_range(r, cx); c.replace("", window, cx); }); }
            }
            None => return false,
        }
        true
    }
    /// Claude answers some keys with a few words under its box: shown here too.
    fn tell(id: String, before: Vec<String>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| for _ in 0..8 {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let done = this.update(cx, |t, cx| {
                let Some(o) = t.open.get(&id).filter(|_| t.active.as_ref() == Some(&id)) else { return true };
                let said = super::keys::said(&before, &o.term.read(cx).screen());
                if let Some(s) = &said { t.say(s.clone(), cx); }
                said.is_some()
            });
            if done.unwrap_or(true) { return; }
        }).detach();
    }
    fn put_aside(&mut self, id: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.aside.insert(id.into(), (text, self.files.remove(id).unwrap_or_default()));
        self.kit = None;
        self.composer.update(cx, |c, cx| c.set_value("", window, cx));
        cx.notify();
    }
    /// Write the message in your text editor; it comes back when you close that.
    fn in_editor(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let text = self.composer.read(cx).value().to_string();
        self.say("Close the editor to bring the text back", cx);
        let before = text.clone();
        let job = cx.background_spawn(async move { super::keys::in_editor(&text) });
        let win = self.window;
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = win.update(cx, |_, window, cx| this.update(cx, |t, cx| match r {
                Ok(v) if v == before => {}
                // you are in another session by now: it waits there
                Ok(v) if t.active.as_ref() != Some(&id) => { t.drafts.insert(id, v); }
                Ok(v) => t.composer.update(cx, |c, cx| fill(c, v, window, cx)),
                Err(e) => t.say(format!("The editor could not be opened. {e}"), cx),
            }));
        }).detach();
    }
    /// Tab behind a "/command" or "@file": writes the rest.
    fn complete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.composer.read(cx).value().to_string();
        if v.starts_with('/') && !v.contains(char::is_whitespace) {
            self.typed(cx);
            // the list may still be loading
            cx.spawn_in(window, async move |this, cx| for _ in 0..30 {
                let done = this.update_in(cx, |t, window, cx| {
                    let Some(k) = t.kit.as_ref().filter(|k| k.slash) else { return true };
                    if *t.composer.read(cx).value() != *v { return true; }
                    if !k.shown.is_empty() { t.kit_pick(0, window, cx); return true; }
                    false
                });
                if done.unwrap_or(true) { return; }
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }).detach();
            return;
        }
        let at = v.rfind(char::is_whitespace).map_or(0, |i| i + v[i..].chars().next().map_or(1, char::len_utf8));
        let Some(q) = v[at..].strip_prefix('@').filter(|q| !q.is_empty()).map(String::from) else { return };
        let Some((id, dir)) = self.active.clone().and_then(|a| self.open.get(&a).map(|o| (a, o.sess.dir.clone()))) else { return };
        let job = ask(cx, "rl-find-files", vec![json!(dir), json!(q)]);
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let Some(f) = r["files"][0].as_str().map(|f| f.replace('\\', "/")) else { return };
            let _ = this.update_in(cx, |t, window, cx| {
                // still the same text
                if t.active.as_ref() != Some(&id) || *t.composer.read(cx).value() != *v { return; }
                let f = if f.contains(' ') { format!("@\"{f}\" ") } else { format!("@{f} ") };
                t.composer.update(cx, |c, cx| fill(c, format!("{}{f}", &v[..at]), window, cx));
            });
        }).detach();
    }
    /// Claude was just told to; it takes a moment to answer.
    fn pushing(&self, id: &str) -> bool { self.pushed.as_ref().is_some_and(|p| p.0 == id && p.1.elapsed() < Duration::from_secs(3)) }
    fn can_send_now(&self, cx: &App) -> bool {
        self.active.as_ref().and_then(|a| self.open.get(a)).is_some_and(|o| o.sess.runtime == "claude" && o.closed.is_none() && o.chat.read(cx).waiting() && kit::status(&o.term.read(cx).screen()).is_some())
    }
    fn composer_key(&mut self, e: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let (k, m) = (e.key.as_str(), e.modifiers);
        let empty = self.composer.read(cx).value().is_empty();
        if self.is_claude() && self.claude_key(&id, e, window, cx) { return cx.stop_propagation(); }
        if k == "tab" && !m.shift && !empty { self.complete(window, cx); return cx.stop_propagation(); }
        let bytes = match k {
            "escape" => Some("\x1b"),
            "tab" if m.shift => Some("\x1b[Z"),
            "tab" if empty => Some("\t"),
            "up" if empty => Some("\x1b[A"), "down" if empty => Some("\x1b[B"), "left" if empty => Some("\x1b[D"), "right" if empty => Some("\x1b[C"),
            // with something selected in the chat it copies that
            "c" if m.control && empty && gpui_base::TextSelection::selected_text(window, cx).trim().is_empty() => Some("\x03"), "o" if m.control => Some("\x0f"), "r" if m.control => Some("\x12"), "t" if m.control => Some("\x14"), "b" if m.control => Some("\x02"),
            _ => None,
        };
        if let Some(b) = bytes { send("terminal-input", vec![json!(id), json!(b)]); cx.stop_propagation(); return; }
        // a copied picture or copied files
        if k == "v" && (m.control || m.alt || m.platform) {
            let Some(item) = super::pasted::clipboard(cx) else { return };
            if let Some(t) = item.text().filter(|t| !t.is_empty()) {
                // Ctrl+Shift+V puts it in as it is
                if !m.shift && super::pasted::is_long(&t) { self.attach(vec![super::pasted::attachment(&t)], cx); cx.stop_propagation(); }
                return;
            }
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
    fn row(&mut self, s: &Sess, key: &str, all: &Rc<Vec<String>>, cx: &mut Context<Self>) -> AnyElement {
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
        let loose = key != "_needs" && self.search.read(cx).value().is_empty();
        let held = self.held.as_deref() == Some(&s.id) && cx.has_active_drag();
        let (key, n) = (key.to_string(), all.iter().position(|i| *i == s.id).unwrap_or(0));
        let carried = Carried { id: id.clone(), key: key.clone(), title: s.title.clone(), grab: Default::default() };
        div().id(SharedString::from(format!("row-{id}"))).group("row").relative().flex().items_center().gap(px(12.)).h(px(34.)).pl(px(14.)).pr(px(8.)).rounded(px(5.)).overflow_hidden().cursor_pointer().text_size(px(15.)).font_weight(FontWeight::MEDIUM)
            .when(on, |d| d.bg(back).child(div().absolute().left_0().right_0().bottom_0().h(px(3.)).bg(hsla(0., 0., 0., 0.22)))).when(!on, |d| d.hover(|s| s.bg(theme::plate2())))
            .child(self.mark(&s.id, on))
            .children((s.runtime != "claude").then(|| div().flex_none().label(px(13.)).text_color(if on { soft } else { theme::t3() }).child(theme::up(agent_label(&s.runtime)))))
            .child(div().flex_1().min_w_0().truncate().text_color(if on { theme::ink() } else if running { theme::t1() } else { theme::t2() }).child(s.title.clone()))
            .child(div().flex_none().label(px(14.)).text_color(soft).child(ago(s.modified)))
            .child(div().absolute().right(px(6.)).top(px(4.)).pl(px(10.)).flex().gap(px(2.)).bg(back).invisible().group_hover("row", |s| s.visible())
                .child(act("pin", if pinned { "pinOn" } else { "pin" }).on_click(cx.listener(move |t, _, _, cx| { cx.stop_propagation(); t.act("toggle-star", vec![json!(id2)], cx) })))
                .child(act("more", "dots").on_click(move |e, window, cx| { cx.stop_propagation(); super::menu::open(session_menu(PopupMenu::default(), &sess2, running, &me2), e.position(), Some(at.get()), window, cx) })))
            .when(held, |d| d.opacity(0.4).cursor_grabbing())
            .when(loose, |d| {
                d.on_drag(carried, |c, grab, _, cx| cx.new(|_| Carried { grab, ..c.clone() })).on_drag_move::<Carried>(cx.listener(move |t, e: &DragMoveEvent<Carried>, _, cx| {
                    let (p, b) = (e.event.position, e.bounds);
                    if b.contains(&p) { t.aim_at(&key, if p.y < b.center().y { n } else { n + 1 }, cx); }
                }))
            })
            .on_click({ let id = id.clone(); cx.listener(move |t, _, window, cx| t.open_session(id.clone(), window, cx)) })
            .row_menu(place, move |m, _, _| session_menu(m, &sess, running, &me)).into_any_element()
    }
    // ---- dragging a session
    fn aim_at(&mut self, key: &str, n: usize, cx: &mut Context<Self>) {
        if self.aim.as_ref().is_some_and(|a| a.0 == key && a.1 == n) { return; }
        self.aim = Some((key.into(), n));
        cx.notify();
    }
    /// Only Claude keeps its chats by folder, so only those can go to another one.
    fn may_go(&self, id: &str, key: &str) -> bool { key == "_pinned" || self.find(id).is_some_and(|s| s.dir == key || (s.runtime == "claude" && !s.shell)) }
    fn drag_list(&mut self, e: &DragMoveEvent<Carried>, cx: &mut Context<Self>) {
        let id = e.drag(cx).id.clone();
        if self.held.as_ref() != Some(&id) { (self.held, self.held_dir) = (Some(id), None); cx.notify(); }
        let (p, b) = (e.event.position, e.bounds);
        if !b.contains(&p) && self.aim.take().is_some() { cx.notify(); }
        self.scroll_edge(p, b, cx);
    }
    fn drag_dir(&mut self, e: &DragMoveEvent<CarriedDir>, cx: &mut Context<Self>) {
        let dir = e.drag(cx).dir.clone();
        if self.held_dir.as_ref() != Some(&dir) { (self.held_dir, self.held) = (Some(dir), None); cx.notify(); }
        let (p, b) = (e.event.position, e.bounds);
        if !b.contains(&p) && self.aim_dir.take().is_some() { cx.notify(); }
        self.scroll_edge(p, b, cx);
    }
    fn dropped_dir(&mut self, c: &CarriedDir, cx: &mut Context<Self>) {
        self.held_dir = None;
        cx.notify();
        let Some(n) = self.aim_dir.take() else { return };
        let mut now = self.dirs.clone();
        put_at(&mut now, &c.dir, n);
        if now == self.dirs { return; }
        let old = self.placed.get("_dirs").cloned().unwrap_or_default();
        self.placed.insert("_dirs".into(), keep_hidden(now, &old));
        self.save_prefs(cx);
    }
    /// Near its upper or lower end the list moves along while something is dragged.
    fn scroll_edge(&mut self, p: Point<Pixels>, b: Bounds<Pixels>, cx: &mut Context<Self>) {
        let was = self.edge;
        let (up, down) = (f32::from(p.y - b.top()), f32::from(b.bottom() - p.y));
        self.edge = if p.x < b.left() || p.x > b.right() { 0. } else if up < 40. { (40. - up).min(40.) / 4. } else if down < 40. { -(40. - down).min(40.) / 4. } else { 0. };
        if was != 0. || self.edge == 0. { return; }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let more = this.update(cx, |t, cx| {
                if !cx.has_active_drag() { t.edge = 0.; }
                if t.edge == 0. { return false; }
                let (at, max) = (t.list_at.offset(), t.list_at.max_offset().y);
                t.list_at.set_offset(point(at.x, (at.y + px(t.edge)).clamp(-max, px(0.))));
                cx.notify();
                true
            });
            if !more.unwrap_or(false) { break; }
        }).detach();
    }
    fn dropped(&mut self, c: &Carried, window: &mut Window, cx: &mut Context<Self>) {
        self.held = None;
        cx.notify();
        let (Some((key, n)), Some(s)) = (self.aim.take(), self.find(&c.id)) else { return };
        if !self.may_go(&c.id, &key) { return self.say("Only Claude sessions can move to another folder", cx); }
        let mut ids = self.groups.get(&key).cloned().unwrap_or_default();
        put_at(&mut ids, &c.id, n);
        self.placed.insert(key.clone(), ids);
        self.save_prefs(cx);
        if key == c.key { return; }
        if (key == "_pinned") != s.pinned { self.act("toggle-star", vec![json!(c.id)], cx); }
        if key != "_pinned" { self.move_to(c.id.clone(), key, window, cx); }
    }
    /// Another folder for a session: it goes on there, with its whole chat.
    fn move_to(&mut self, id: String, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.find(&id).filter(|s| s.dir != dir) else { return };
        if s.runtime != "claude" || s.shell { return self.say("Only Claude sessions can move to another folder", cx); }
        if !std::path::Path::new(&dir).is_dir() { return self.say("That folder is not there anymore", cx); }
        if self.busy.contains(&id) {
            self.confirm(format!("Move to {}?", last_seg(&dir)), "It is still working. What it is doing now will be cut off, then it starts again in the new folder.", "Move", move |t, w, cx| t.move_now(id, dir, w, cx), cx);
        } else { self.move_now(id, dir, window, cx); }
    }
    fn move_now(&mut self, id: String, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let ran = self.live.contains(&id);
        let mode = mode_opts(self.open.get(&id).and_then(|o| kit::mode(&o.term.read(cx).screen())));
        self.stop_then(vec![id.clone()], window, cx, move |t, ok, window, cx| {
            if !ok { return t.say("It did not stop. Try again", cx); }
            let job = ask(cx, "move-session", vec![json!(id), json!(dir)]);
            cx.spawn_in(window, async move |this, cx| {
                let r = job.await;
                let _ = this.update_in(cx, |t, window, cx| {
                    let Some(mut s) = t.find(&id) else { return };
                    let moved = r["ok"] == true || r["none"] == true;
                    if moved {
                        s.dir = dir.clone();
                        for f in &mut t.folders { f.1.retain(|x| x.id != id); }
                        if let Some(p) = t.pending.iter_mut().find(|p| p.id == id) { p.dir = dir.clone(); }
                        else if let Some(f) = t.folders.iter_mut().find(|f| f.0 == dir) { f.1.push(s.clone()); } else { t.folders.push((dir.clone(), vec![s.clone()])); }
                        t.say(format!("Moved to {}", last_seg(&dir)), cx);
                    } else { t.say(r["error"].as_str().unwrap_or("Could not move it").to_string(), cx); }
                    // the views belong to a folder: make them again
                    if t.open.remove(&id).is_some() {
                        t.mount(s.clone(), window, cx);
                        if ran { t.start(s, r["none"] == true, mode, cx); }
                        else if let Some(o) = t.open.get_mut(&id) { o.closed = Some(String::new()); o.term.update(cx, |t, _| t.closed = true); }
                        if t.active.as_ref() == Some(&id) { t.focus_input(window, cx); }
                    }
                    t.load(cx);
                    cx.notify();
                });
            }).detach();
        });
    }
    fn move_browse(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let job = ask(cx, "browse-folder", vec![]);
        cx.spawn_in(window, async move |this, cx| {
            let Some(dir) = job.await.as_str().map(String::from) else { return };
            let _ = this.update_in(cx, |t, window, cx| t.move_to(id, dir, window, cx));
        }).detach();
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
        let every = Rc::new(ids.clone());
        self.groups.insert(key.into(), ids.clone());
        // where the dragged session would go
        let held = self.held.clone().filter(|_| cx.has_active_drag());
        let aim = held.as_ref().and_then(|h| self.aim.as_ref().filter(|a| a.0 == key && self.may_go(h, key)).map(|a| (a.1, ids.contains(h))));
        let into = aim.is_some_and(|a| !a.1);
        // not where it already is
        let aim = aim.map(|a| a.0).filter(|a| ids.iter().position(|i| Some(i) == held.as_ref()).is_none_or(|p| p != *a && p + 1 != *a));
        let k3 = key.to_string();
        let me = cx.entity();
        let head = div().id(SharedString::from(format!("sec-{key}"))).group("sec").flex().items_center().gap(px(8.)).h(px(28.)).px(px(8.)).cursor_pointer().label(px(14.)).rounded(px(5.)).text_color(if into { theme::t1() } else { theme::t3() }).when(into, |d| d.bg(theme::plate2())).hover(|s| s.text_color(theme::t2()))
            .when(key != "_needs" && !q, |d| d.on_drag_move::<Carried>(cx.listener(move |t, e: &DragMoveEvent<Carried>, _, cx| if e.bounds.contains(&e.event.position) { t.aim_at(&k3, 0, cx); })))
            .when_some(dir.clone().filter(|_| !q), |d, dir| {
                let c = CarriedDir { dir, card: Carried { id: String::new(), key: String::new(), title: name.to_string(), grab: Point::default() } };
                d.on_drag(c, |c, at, _, cx| { let mut c = c.clone(); c.card.grab = at; cx.new(|_| c) })
            })
            .child(Self::icon("chev", 11., theme::t3()).with_transformation(Transformation::rotate(percentage(if shut { 0.75 } else { 0. }))))
            .child(div().flex_1().min_w_0().truncate().child(theme::up(name)))
            .children(dir.clone().map(|d| div().id("add").invisible().group_hover("sec", |s| s.visible()).px(px(4.)).child(Self::icon("plusS", 13., theme::t2()))
                .on_click(cx.listener(move |t, _, window, cx| { cx.stop_propagation(); t.new_session(d.clone(), "claude", Map::new(), window, cx); }))))
            .child(div().text_color(theme::t4()).child(n.to_string()))
            .on_click(cx.listener(move |t, _, _, cx| { if !t.closed_secs.remove(&k1) { t.closed_secs.insert(k1.clone()); } t.save_prefs(cx); cx.notify(); }));
        let head = match dir { Some(d) => head.row_menu(Default::default(), move |m, _, _| folder_menu(m, &d, &ids, &me)).into_any_element(), None => head.into_any_element() };
        let more = hidden > 0 || (!q && self.expanded.contains(key) && n > 5 && !shut);
        let mut rows: Vec<AnyElement> = vis.iter().map(|s| self.row(s, key, &every, cx)).collect();
        if let Some(a) = aim { rows.insert(a.min(rows.len()), drop_line(-1.)); }
        div().pt(px(10.)).child(head).children(rows)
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
        self.groups.clear();
        let mut out = vec![];
        let (needs, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|s| self.attention.contains(&s.id));
        let (mut pinned, rest): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| s.pinned);
        if let Some(mine) = self.placed.get("_pinned") { arrange(&mut pinned, mine, |s| &s.id); }
        let needs_first: Vec<String> = needs.iter().chain(&pinned).map(|s| s.id.clone()).collect();
        if !needs.is_empty() { out.push(self.section("_needs", "Needs you", None, needs, cx)); }
        if !pinned.is_empty() { out.push(self.section("_pinned", "Pinned", None, pinned, cx)); }
        let mut dirs: Vec<(String, Vec<Sess>)> = vec![];
        for s in rest { match dirs.iter_mut().find(|d| d.0 == s.dir) { Some(d) => d.1.push(s), None => dirs.push((s.dir.clone(), vec![s])) } }
        for (d, ss) in &mut dirs { if let Some(mine) = self.placed.get(d) { arrange(ss, mine, |s| &s.id); } }
        if let Some(mine) = self.placed.get("_dirs") { arrange(&mut dirs, mine, |d| &d.0); }
        self.listed = needs_first.into_iter().chain(dirs.iter().flat_map(|d| d.1.iter().map(|s| s.id.clone()))).collect();
        self.dirs = dirs.iter().map(|d| d.0.clone()).collect();
        // where a dragged project would go, unless it is there already
        let held = self.held_dir.clone().filter(|_| cx.has_active_drag());
        let at = held.as_ref().and_then(|h| self.dirs.iter().position(|d| d == h));
        let line = self.aim_dir.filter(|n| at.is_some_and(|p| p != *n && p + 1 != *n));
        let last = dirs.len();
        for (i, (d, ss)) in dirs.into_iter().enumerate() {
            let n = last_seg(&d);
            if line == Some(i) { out.push(drop_line(4.)); }
            let sec = self.section(&d, &n, Some(d.clone()), ss, cx);
            out.push(div().id(SharedString::from(format!("dir-{d}"))).when(at == Some(i), |x| x.opacity(0.4))
                .on_drag_move::<CarriedDir>(cx.listener(move |t, e: &DragMoveEvent<CarriedDir>, _, cx| {
                    let (p, b) = (e.event.position, e.bounds);
                    if !b.contains(&p) { return; }
                    let n = if p.y > b.center().y { i + 1 } else { i };
                    if t.aim_dir != Some(n) { t.aim_dir = Some(n); cx.notify(); }
                })).child(sec).into_any_element());
        }
        if last > 0 && line == Some(last) { out.push(drop_line(4.)); }
        let none = out.is_empty() && self.loaded;
        div().relative().flex_none().w(self.side_w).h_full().flex().flex_col().border_r_1().border_color(theme::line())
            .child(div().p(px(16.)).pb(px(6.)).flex().gap(px(10.))
                .child(div().flex_1().min_w_0().h(px(38.)).pl(px(12.)).flex().items_center().rounded(px(5.)).bg(theme::plate()).border_1().border_color(theme::line()).child(Self::icon("find", 15., theme::t4())).child(div().flex_1().min_w_0().child(Input::new(&self.search).appearance(false).bordered(false))))
                .child(Self::square("projects", "folder").on_click(cx.listener(|t, _, window, cx| t.open_page(Tab::Projects, window, cx))))
                .child(Self::square("gear", "gear").on_click(cx.listener(|t, _, window, cx| t.open_page(Tab::Settings, window, cx))))
                .child(Self::square("new", "plusS").on_click(cx.listener(|t, _, window, cx| t.new_elsewhere(window, cx)))))
            .child(div().id("list").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.list_at)
                .on_drag_move::<Carried>(cx.listener(|t, e: &DragMoveEvent<Carried>, _, cx| t.drag_list(e, cx))).on_drop(cx.listener(|t, c: &Carried, window, cx| t.dropped(c, window, cx)))
                .on_drag_move::<CarriedDir>(cx.listener(|t, e: &DragMoveEvent<CarriedDir>, _, cx| t.drag_dir(e, cx))).on_drop(cx.listener(|t, c: &CarriedDir, _, cx| t.dropped_dir(c, cx))).px(px(12.)).pb(px(18.)).children(out)
                .children(none.then(|| div().p(px(12.)).text_color(theme::t3()).child(if q.is_empty() { "No sessions yet. Press + to start one.".to_string() } else { format!("No session matches \"{q}\".") }))))
            .children(matches!(self.update["state"].as_str(), Some("ready" | "in-place")).then(|| div().id("update-ready").mx(px(16.)).mb(px(12.)).p(px(12.)).rounded(px(6.)).bg(theme::plate2()).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(div().text_color(theme::t1()).child("Update ready")).child(div().text_size(px(14.)).text_color(theme::t3()).child("Click to restart. Your sessions keep running"))
                .on_click(cx.listener(|t, _, _, cx| t.restart_relay(if t.update["state"] == "ready" { "updater-install" } else { "rl-restart" }, cx)))))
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
        let id = s.id.clone();
        div().flex_none().h(px(90.)).px(px(24.)).flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w_0().child(div().truncate().heading(px(28.)).text_color(theme::t1()).child(theme::up(&s.title)))
                .child(div().pt(px(4.)).flex().gap(px(8.)).label(px(15.)).text_color(theme::t3()).child(theme::up(&last_seg(&s.dir))).child("•").child(div().text_color(col).child(theme::up(word)))))
            .children((!s.shell).then(|| div().relative().flex_none().flex().p(px(3.)).rounded(px(6.)).bg(theme::inset()).border_1().border_color(theme::line()).child(thumb).child(tab(Mode::Chat, "Chat", cx)).child(tab(Mode::Terminal, "Terminal", cx)).child(tab(Mode::Split, "Split", cx)).child(tab(Mode::Code, "Code", cx))))
            .children((st != State::Idle).then(|| Self::square("stop", "stop").on_click(cx.listener(move |t, _, window, cx| {
                let id = id.clone();
                if t.busy.contains(&id) { t.confirm("Stop this session?", "It is still working. You can open the chat again later.", "Stop", move |t, w, cx| t.stop(id, w, cx), cx); } else { t.stop(id, window, cx); }
            }))))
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
    /// The choices of a button, inside the message box. `fade`: others take their place.
    fn choices(&self, m: Drop, fade: bool, used: u64, raw: &str, cx: &Context<Self>) -> AnyElement {
        let (what, fold) = (m.what, self.fold);
        let cur = self.values.get(what).and_then(|now| choice_now(what, now));
        let list = choices_of(what);
        let live = !fade && fold.open;
        let place = move |d: Stateful<Div>, i: usize, n: usize| {
            let (y, d) = (tiles::spot(i, n), d.absolute().left_0().right_0().h(px(tiles::ROW)).rounded(px(5.)));
            if fade { return d.bottom(px(y)).into_any_element(); }
            d.with_animation(SharedString::from(format!("tile {i} {}", fold.turn)), Animation::new(fold.len()), move |d, t| d.bottom(px(tiles::pose(y, i, fold.ms(t))))).into_any_element()
        };
        let all: Vec<AnyElement> = if what == "context" {
            let at = kit::compact_at(raw);
            let part = (used as f32 / at as f32).min(1.);
            let c = if part >= 0.9 { theme::danger() } else if part >= 0.7 { rgb(0xffb648).into() } else { theme::accent() };
            let row = div().size_full().pl(px(14.)).pr(px(5.)).flex().items_center().gap(px(14.))
                .child(div().flex_none().label(px(15.)).text_color(theme::t2()).child(theme::up(&format!("{} of {} used", kit::short(used), kit::short(at)))))
                .child(div().flex_1().min_w_0().h(px(4.)).rounded(px(2.)).bg(theme::t1().opacity(0.08)).child(div().h_full().rounded(px(2.)).w(relative(part)).bg(c)))
                .child(div().id("compact").flex_none().h(px(34.)).px(px(12.)).flex().items_center().gap(px(8.)).rounded(px(5.)).cursor_pointer().label(px(15.)).text_color(theme::t1()).bg(theme::plate3()).hover(|s| s.bg(theme::line2())).child(Self::icon("archive", 14., theme::t3())).child(theme::up("Compact now")).on_click(cx.listener(move |t, _, _, cx| {
                    if !live { return; }
                    t.close_drop(cx);
                    let Some(id) = t.active.clone() else { return };
                    let rows = t.rows(&id, cx);
                    if kit::status(&rows).is_some() || screen_state(&rows) != Screen::Ready { return t.say("Wait until Claude is done", cx); }
                    send("terminal-input", vec![json!(id), json!("\x15/compact")]);
                    cx.spawn(async move |_, cx| { cx.background_executor().timer(Duration::from_millis(250)).await; send("terminal-input", vec![json!(id), json!("\r")]); }).detach();
                    t.say("Compacting…", cx);
                })));
            vec![place(div().id("used").bg(theme::plate2()).child(row), 0, 1)]
        } else {
            list.iter().enumerate().map(|(i, &(_, label, about))| {
                let (on, hot) = (cur == Some(i), m.sel == Some(i));
                let lit = if on || hot { theme::accent() } else { theme::t4() };
                let mark = if what == "effort" {
                    // how much of it
                    div().flex_none().h(px(13.)).flex().items_end().gap(px(2.)).children((0..list.len()).map(|k| div().w(px(3.)).h(px(5. + 2. * k as f32)).rounded(px(1.)).bg(if k <= i { lit } else { theme::t1().opacity(0.1) }))).into_any_element()
                } else {
                    let mark = svg().path(if on || m.picked && hot { "ui/dia.svg" } else { "ui/diao.svg" }).size(px(12.)).flex_none().text_color(lit);
                    if hot && m.moves > 0 { mark.with_animation(SharedString::from(format!("spin {}", m.moves)), Animation::new(Duration::from_millis(250)), |v, t| v.with_transformation(Transformation::rotate(percentage(0.25 * glide(t))))).into_any_element() } else { mark.into_any_element() }
                };
                let body = div().size_full().px(px(14.)).flex().items_center().gap(px(12.)).child(div().flex_none().w(px(23.)).flex().justify_center().child(mark))
                    .child(div().flex_1().min_w_0().child(div().label(px(17.)).line_height(px(20.)).text_color(theme::t1()).child(theme::up(label))).child(div().text_size(px(13.)).line_height(px(17.)).truncate().text_color(theme::t3()).child(about)))
                    .children(on.then(|| div().flex_none().px(px(7.)).h(px(20.)).flex().items_center().rounded(px(3.)).bg(theme::accent()).label(px(12.)).text_color(theme::ink()).child(theme::up("Now"))));
                let tile = div().id((what, i)).cursor_pointer().bg(if m.picked && hot { theme::plate2().blend(theme::accent().opacity(0.16)) } else if hot { theme::plate3() } else { theme::plate2() })
                    .on_hover(cx.listener(move |t, on: &bool, _, cx| if *on && live { t.point(Some(i), cx) })).on_click(cx.listener(move |t, _, _, cx| if live { t.choose(i, cx) }))
                    .child(body)
                    .children(hot.then(|| div().absolute().left_0().top(px(12.)).bottom(px(12.)).w(px(3.)).rounded(px(2.)).bg(theme::accent())));
                place(tile, i, list.len())
            }).collect()
        };
        let layer = div().absolute().inset_0().children(all);
        if fade { layer.with_animation(SharedString::from(format!("fade {}", m.n)), Animation::new(DROP_OUT), |d, t| d.opacity(1. - t)).into_any_element() } else { layer.into_any_element() }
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
        // its Stop is for Claude, not for the agent on screen
        let status = kit::status(&rows).filter(|_| self.agent_on.is_none());
        self.picked.retain(|_, v| v.1.elapsed() < Duration::from_secs(30));
        let just = |w: &'static str| self.picked.get(&(id.clone(), w)).map(|v| v.0.clone());
        let raw = chat.as_ref().and_then(|c| c.0.clone()).unwrap_or_default();
        // nothing sent yet, so nothing saved: Claude's screen says it
        let first = if raw.is_empty() { kit::first_choice(&rows) } else { Default::default() };
        let model = just("model").or((!raw.is_empty()).then(|| model_name(&raw))).or(first.0);
        let effort = just("effort").or(chat.as_ref().and_then(|c| c.1.clone())).or(first.1);
        let used = self.open.get(&id).map(|o| o.chat.read(cx).thread.ctx).unwrap_or(0);
        // a test session never talked to Claude: show the buttons it would have
        #[cfg(feature = "testing")]
        let (model, effort, used) = (model.or(Some("Opus 5.6".into())), effort.or(Some("Medium".into())), used.max(62_000));
        let claude = self.open.get(&id).is_some_and(|o| o.sess.runtime == "claude");
        let pct = (used * 100 / kit::compact_at(&raw)).min(100);
        let vals = [("model", "Model", model), ("effort", "Effort", effort), ("mode", "Mode", kit::mode(&rows).map(String::from)), ("context", "Context", (used > 0).then(|| format!("{pct}%")))];
        // a narrow chat keeps the values and drops the names
        let narrow = (self.win_w - self.side_w) * if matches!(self.mode(), Mode::Split | Mode::Code) { self.chat_w } else { 1. } < px(640.);
        let mut ctx_pill = None;
        let mut pills: Vec<AnyElement> = vec![];
        let (opening, turn) = (self.plus, self.plus_at.0);
        // beside the "+" buttons there is only room for the values
        let room = (self.win_w - self.side_w) * if matches!(self.mode(), Mode::Split | Mode::Code) { self.chat_w } else { 1. };
        // the widths, to lay everything out as one block
        let text = WindowTextSystem::new(cx.text_system().clone());
        let wide = |t: &str| { let t = theme::up(t); let (f, size) = theme::label_font(15.); let n = t.len(); f32::from(text.shape_line(t, size, &[TextRun { len: n, font: f, color: theme::t1(), background_color: None, underline: None, strikethrough: None }], None).width).ceil() };
        let (mut base, mut ctx_w) = (bricks::H + 8. - bricks::GAP, 0.);
        for (k, name, v) in vals.into_iter().filter(|_| claude).filter_map(|(k, name, v)| v.map(|v| (k, name, v))) {
            let on = self.drop.is_some_and(|d| d.what == k);
            // Claude writes "opus-5-6" and "medium"; the menu's own spelling where it is the same thing
            let v = match choice_now(k, &v) { Some(i) if k != "model" || choices_of(k)[i].1.eq_ignore_ascii_case(&v) => choices_of(k)[i].1.to_string(), _ => { let mut c = v.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() } };
            let w = 24. + wide(&v) + if narrow { 0. } else { wide(name) + 7. };
            if k == "context" { ctx_w = w + 8. } else { base += w + bricks::GAP }
            let warn = if pct >= 90 { theme::danger() } else { rgb(0xffb648).into() };
            let ctx = k == "context";
            let c = if on { theme::ink() } else if ctx && pct >= 70 { warn } else { theme::t1() };
            let now = v.clone();
            self.values.insert(k, v.clone());
            let pill = div().id(k).relative().h(px(34.)).w(px(w)).flex_none().flex().items_center().justify_center().gap(px(7.)).rounded(px(5.)).cursor_pointer().label(px(15.)).active(|s| s.top(px(1.)))
                .map(|d| if on { d.bg(theme::paper()) } else { d.bg(theme::plate2()).hover(|s| s.bg(theme::plate3())) })
                .children((!narrow).then(|| div().flex_none().whitespace_nowrap().text_color(if on { theme::ink().opacity(0.55) } else { theme::t4() }).child(theme::up(name))))
                // a new value rolls up into place
                .child(div().relative().text_color(c).child(theme::up(&v)).with_animation(SharedString::from(format!("roll {k} {v}")), Animation::new(Duration::from_millis(420)), |d, t| { let t = glide(t); d.opacity(t).top(px(11. * (1. - t))) }))
                .children(ctx.then(|| div().absolute().left(px(10.)).right(px(10.)).bottom(px(3.)).h(px(2.)).rounded(px(1.)).bg(if on { theme::ink().opacity(0.15) } else { theme::t1().opacity(0.08) }).child(div().h_full().rounded(px(1.)).w(relative(pct as f32 / 100.)).bg(if pct >= 70 { warn } else if on { theme::ink() } else { theme::accent() }))))
                .on_click(cx.listener(move |t, _, _, cx| t.open_drop(k, &now, cx))).into_any_element();
            if ctx { ctx_pill = Some(pill) } else { pills.push(pill) }
        }
        let (from, len) = (self.plus_from, self.plus_len());
        // every part of the movement runs on this one clock
        let clock = move |t: f32| bricks::clock(opening, from, t);
        let cats = (opening || self.plus_at.1.elapsed() < len).then(|| {
            let mut ws = [0.; 7];
            for (w, c) in ws.iter_mut().zip(kit::CATS) { *w = 24. + wide(c.2).ceil() + if narrow { 0. } else { 21. }; }
            let (spots, tall, over) = bricks::block(&ws, base, f32::from(room) - 70. - 54. - 8. - ctx_w, f32::from(room) - 70. - 54.);
            let tosses = bricks::toss(self.plus_seed);
            let buttons: Vec<AnyElement> = kit::CATS.iter().enumerate().map(|(i, &(id, icon, name, _))| {
                let (on, s, toss) = (self.kit.as_ref().is_some_and(|k| k.cat == id), spots[i], tosses[i]);
                div().id(id).absolute().left(px(s.x)).bottom(px(s.y)).w(px(s.w)).h(px(bricks::H)).flex().items_center().justify_center().gap(px(7.)).rounded(px(5.)).cursor_pointer().whitespace_nowrap().label(px(15.)).text_color(theme::t1())
                    .map(|d| if on { d.bg(theme::plate3()) } else { d.bg(theme::plate2()).hover(|s| s.bg(theme::plate3())) })
                    .child(div().relative().flex_none().flex().items_center().gap(px(7.))
                        .children((!narrow).then(|| Self::icon(icon, 14., if on { theme::accent() } else { theme::t3() }))).child(div().flex_none().when(on && narrow, |d| d.text_color(theme::accent())).child(theme::up(name))))
                    .on_click(cx.listener(move |t, _, window, cx| if t.plus { t.kit_cat(id, window, cx) }))
                    .with_animation(SharedString::from(format!("{id} {turn}")), Animation::new(len), move |d, t| d.opacity(if bricks::pose(s, &toss, tall, clock(t)).down { 1. } else { 0. })).into_any_element()
            }).collect();
            let colors = (theme::plate2(), theme::plate(), theme::t1(), theme::t3());
            let words: Vec<bricks::Word> = kit::CATS.iter().map(|&(id, icon, name, _)| bricks::Word { path: if theme::up("a") == "A" { format!("ui/word-{id}.svg").into() } else { "".into() }, w: wide(name), icon: (!narrow).then(|| format!("ui/{icon}.svg").into()) }).collect();
            let layer = div().absolute().inset_0().overflow_hidden()
                .child(div().absolute().inset_0().with_animation(SharedString::from(format!("bricks {turn}")), Animation::new(len), move |d, t| d.children(bricks::flying(&spots, &tosses, &words, tall, clock(t), colors))))
                .children(buttons);
            (layer, div().with_animation(SharedString::from(format!("room {turn}")), Animation::new(len), move |d, t| d.h(px(bricks::air(tall, clock(t))))), over)
        }).map(|(l, s, o)| ((Some(l), Some(s)), o));
        let ((layer, space), over) = cats.unwrap_or(((None, None), 0.));
        // these make room for the ones that land beside the cross
        let push = div().with_animation(SharedString::from(format!("over {turn}")), Animation::new(len), move |d, t| d.pl(px(over * bricks::spring(clock(t), 0.022, 0.72))));
        let pills = div().flex().child(push).child(div().relative().flex().flex_wrap().gap(px(6.)).children(pills));
        // what one of them opened
        if let Some(d) = self.drop { self.fold.fit(choices_of(d.what).len().max(1)); }
        let fold = self.fold;
        let tray = (fold.open || fold.moving()).then(|| {
            let old = self.gone.filter(|g| !fold.open || g.1.elapsed() < DROP_OUT).map(|g| g.0);
            let layers: Vec<AnyElement> = old.into_iter().chain(self.drop).map(|d| self.choices(d, fold.open && self.drop != Some(d), used, &raw, cx)).collect();
            // cut off right above the buttons, with a little air at the top for the bounce
            div().relative().child(div().absolute().left_0().right_0().bottom_0().top(px(-6.)).overflow_hidden().children(layers))
                .with_animation(SharedString::from(format!("tray {}", fold.turn)), Animation::new(fold.len()), move |d, t| d.h(px(fold.height(t))))
        });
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
                    .child(div().px(px(4.)).h(px(16.)).flex().items_center().rounded(px(3.)).border_1().border_color(theme::line2()).text_color(theme::t2()).label(px(11.)).child(theme::up("Ctrl Enter"))).child(theme::up(if self.pushing(&id) { "Sending" } else { "Send now" }))
                    .on_click(cx.listener(|t, _, _, cx| t.send_now(cx)))))
                .children(queued.then(|| { let sid = sid.clone(); div().id("back").flex_none().px(px(6.)).h(px(22.)).flex().items_center().gap(px(6.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).label(px(13.)).text_color(theme::t3())
                    .child(div().px(px(4.)).h(px(16.)).flex().items_center().rounded(px(3.)).border_1().border_color(theme::line2()).text_color(theme::t2()).label(px(11.)).child(theme::up("Up"))).child(theme::up("Take back"))
                    .on_click(cx.listener(move |t, _, _, _| { t.taken_back = Some(Instant::now()); send("terminal-input", vec![json!(sid), json!("\x1b[A")]); })) }))
                .child(div().id("halt").flex_none().px(px(6.)).h(px(22.)).flex().items_center().gap(px(6.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).label(px(13.)).text_color(theme::t3())
                    .child(div().px(px(4.)).h(px(16.)).flex().items_center().rounded(px(3.)).border_1().border_color(theme::line2()).text_color(theme::t2()).label(px(11.)).child(theme::up("Esc"))).child(theme::up("Stop"))
                    .on_click(cx.listener(move |t, _, _, _| { t.taken_back = Some(Instant::now()); send("terminal-input", vec![json!(sid), json!("\x1b")]); })))
        });
        let todos = self.open.get(&id).map(|o| o.chat.read(cx).thread.todos.clone()).filter(|_| self.agent_on.is_none()).unwrap_or_default();
        let done = todos.iter().filter(|t| t.2 == "completed").count();
        let list = (done < todos.len()).then(|| div().id("todos").mb(px(8.)).max_h(px(170.)).overflow_y_scroll().px(px(14.)).py(px(10.)).rounded(px(6.)).bg(theme::plate()).flex().flex_col().gap(px(4.)).text_size(px(15.))
            .child(div().label(px(14.)).text_color(theme::t3()).child(theme::up(&format!("{done} of {} done", todos.len()))))
            .children(todos.iter().map(|t| div().flex().items_center().gap(px(9.)).child(svg().path(match t.2.as_str() { "completed" => "ui/check.svg", "in_progress" => "ui/dia.svg", _ => "ui/diao.svg" }).size(px(11.)).flex_none().text_color(if t.2 == "in_progress" { theme::accent() } else { theme::t4() })).child(div().min_w_0().text_color(match t.2.as_str() { "completed" => theme::t4(), "in_progress" => theme::t1(), _ => theme::t2() }).child(t.1.clone())))));
        div().flex_none().px(px(24.)).pb(px(18.)).pt(px(8.)).children(list).children(line).child(div().relative().rounded(px(6.)).bg(theme::plate()).border_1().border_color(theme::line2()).p(px(10.))
            .when(self.drop.is_some(), |d| d.on_mouse_down_out(cx.listener(|t, _, _, cx| t.close_drop(cx))))
            .children(kit)
            .children((starting || working).then(|| div().absolute().top(px(-1.)).left(px(6.)).right(px(6.)).h(px(2.)).overflow_hidden().child(div().absolute().h_full().w(relative(0.25)).flex()
                // only along the straight part of the edge, and soft at both ends: the corners are round
                .children([(0., 1.), (1., 0.)].map(|(a, b)| div().h_full().flex_1().bg(linear_gradient(90., linear_color_stop(theme::accent().opacity(a), 0.), linear_color_stop(theme::accent().opacity(b), 1.))))).with_animation("run", Animation::new(Duration::from_millis(1300)).repeat().with_easing(ease_in_out), |d, t| d.left(relative(t * 1.25 - 0.25)).opacity((t * std::f32::consts::PI).sin().max(0.))))))
            .children((!files.is_empty()).then(|| { let window_of = self.window; div().flex().flex_wrap().gap(px(8.)).pb(px(8.)).children(files.iter().enumerate().map(|(k, f)| {
                if let Some(text) = super::pasted::text_of(f) {
                    let text: SharedString = text.to_string().into();
                    let group = SharedString::from(format!("paste {k}"));
                    return super::pasted::card(("att", k), &text).relative().group(group.clone()).on_click(cx.listener(move |t, _, _, cx| { t.reading = Some(super::pasted::Open::new(text.clone())); cx.notify(); }))
                        .child(div().id("drop").absolute().top(px(5.)).right(px(5.)).size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).bg(theme::plate3()).child(Self::icon("x", 10., theme::t1()))
                            .on_click(cx.listener(move |t, _, _, cx| { cx.stop_propagation(); if let Some(l) = t.active.clone().and_then(|a| t.files.get_mut(&a)) { if k < l.len() { l.remove(k); } } cx.notify(); })));
                }
                let (pic, path) = (super::chat::is_image(f), f.clone());
                let (icon, name) = super::chat::file_look(f);
                div().id(("att", k)).relative().h(px(52.)).rounded(px(5.)).bg(theme::plate2()).hover(|s| s.bg(theme::plate3())).flex().items_center().gap(px(8.)).px(px(8.)).cursor_pointer()
                    .map(|d| if pic { d.child(img(std::path::PathBuf::from(f)).h(px(40.)).max_w(px(80.)).rounded(px(3.))) } else { d.child(Self::icon(icon, 15., theme::t3())).child(div().max_w(px(260.)).truncate().child(name)) })
                    .on_click(cx.listener(move |t, _, window, cx| t.open_path(path.clone(), window, cx)))
                    .context_menu({
                        let (me, f, at) = (cx.entity(), f.clone(), window_of);
                        move |m, _, _| { let me = me.clone(); super::files::path_menu(m, f.clone(), move |d, p, cx| { let me = me.clone(); cx.defer(move |cx| { let _ = at.update(cx, |_, window, cx| me.update(cx, |t, cx| t.path_do(d, p, window, cx))); }); }) }
                    })
                    // only the cross takes it away
                    .child(div().id("drop").flex_none().size(px(24.)).flex().items_center().justify_center().rounded(px(4.)).hover(|s| s.bg(theme::line2())).child(Self::icon("x", 12., theme::t3()))
                        .on_click(cx.listener(move |t, _, _, cx| { cx.stop_propagation(); if let Some(l) = t.active.clone().and_then(|a| t.files.get_mut(&a)) { if k < l.len() { l.remove(k); } } cx.notify(); })))
            })) }))
            .children(self.to.as_ref().filter(|t| t.0 == id).map(|(_, a)| div().flex().pb(px(6.)).child(div().id("to").h(px(24.)).max_w_full().px(px(8.)).flex().items_center().gap(px(7.)).rounded(px(4.)).bg(theme::plate2()).cursor_pointer().hover(|s| s.bg(theme::plate3()))
                .child(div().flex_none().label(px(13.)).text_color(theme::accent()).child(theme::up("To agent"))).child(div().min_w_0().truncate().text_size(px(14.)).text_color(theme::t1()).child(a.desc.clone())).child(Self::icon("x", 10., theme::t3()))
                .on_click(cx.listener(|t, _, window, cx| t.see_main(window, cx))))))
            .child(div().on_mouse_down(MouseButton::Left, cx.listener(|t, _, _, cx| t.close_drop(cx))).child(Textarea::new(&self.composer).appearance(false).bordered(false)))
            .child(div().h(px(6.)))
            .children(tray)
            .child(div().relative().children(layer).children(space).child(div().flex().items_end().gap(px(8.))
                .child(div().id("attach").size(px(34.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().map(|d| if opening { d.bg(theme::paper()) } else { d.bg(theme::plate2()).hover(|s| s.bg(theme::plate3())) })
                    // the plus turns into a cross
                    .child(Self::icon("plusS", 14., if opening { theme::ink() } else { theme::t1() }).with_animation(SharedString::from(format!("turn {turn}")), Animation::new(len), move |v, t| v.with_transformation(Transformation::rotate(percentage(0.125 * bricks::spring(clock(t), 0.024, 0.5)))))).on_click(cx.listener(|t, _, window, cx| {
                    t.kit = None;
                    t.close_drop(cx);
                    t.set_plus(!t.plus, cx);
                    t.composer.update(cx, |c, cx| c.focus(window, cx));
                    cx.notify();
                })))
                .child(div().flex_1().min_w_0().child(pills))
                .child(div().relative().flex_none().flex().gap(px(8.)).children(ctx_pill).child(div().id("send").w(px(46.)).h(px(34.)).flex_none().flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().bg(if ready { theme::paper() } else { theme::plate2() }).child(Self::icon("send", 16., if ready { theme::ink() } else { theme::t4() })).on_click(cx.listener(|t, _, window, cx| t.submit(window, cx))))))))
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
        let (term, chat, files) = (o.term.clone(), self.chat_of(id).unwrap_or_else(|| o.chat.clone()), o.files.clone());
        let has_text = !o.chat.read(cx).thread.items.is_empty();
        let cover_term = !o.up && o.closed.is_none();
        let cover = cover_term.then(|| Self::loading(o).into_any_element());
        let ended = o.closed.clone();
        let (card, panel, id2) = (o.card.clone(), o.card.read(cx).panel.as_ref().map(|p| p.side), id.to_string());
        // a question of a shape the cards don't know: its text, with the keys to answer it
        let screen = if o.up && panel.is_none() && !sess.shell && !o.card.read(cx).quiet() { o.term.read(cx).screen() } else { vec![] };
        let asking: Vec<String> = if screen_state(&screen) == Screen::Asking { let l: Vec<String> = screen.into_iter().filter(|l| !l.trim().is_empty()).collect(); l[l.len().saturating_sub(16)..].to_vec() } else { vec![] };
        let head = self.header(&sess, cx).into_any_element();
        let stopped = ended.map(|why| {
            let id = id.to_string();
            div().flex_none().mx(px(24.)).mb(px(18.)).p(px(16.)).rounded(px(6.)).bg(theme::plate()).flex().items_center().gap(px(14.))
                .child(div().flex_1().min_w_0().child(div().heading(px(20.)).text_color(theme::t1()).child(theme::up("This session is stopped"))).child(div().pt(px(4.)).text_color(theme::t3()).child(if why.is_empty() { "The chat is saved. Continue it any time.".to_string() } else { why })))
                .child(div().id("again").flex_none().h(px(38.)).px(px(16.)).flex().items_center().rounded(px(5.)).bg(theme::paper()).cursor_pointer().label(px(16.)).text_color(theme::ink()).child(theme::up("Continue")).on_click(cx.listener(move |t, _, window, cx| t.open_session(id.clone(), window, cx)))).into_any_element()
        });
        let talk = |t: &mut Self, cover: Option<AnyElement>, cx: &mut Context<Self>| {
            let small = (t.win_w - t.side_w) * if matches!(t.mode(), Mode::Split | Mode::Code) { t.chat_w } else { 1. } < px(640.);
            let foot = match (stopped, panel) {
                (Some(s), _) => s,
                (None, Some(true)) => div().child(card).child(t.composer(cx)).into_any_element(),
                (None, Some(false)) => card.into_any_element(),
                (None, None) if !asking.is_empty() => Self::asking(&id2, &asking).into_any_element(),
                (None, None) => t.composer(cx).into_any_element(),
            };
            div().size_full().flex().flex_col().children(t.seen_bar(&id2, cx)).child(div().relative().flex_1().min_h_0().child(chat.clone()).children(cover)).child(foot).children(t.crew_list(&id2, small, cx))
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
                out_page = Some(self.leaving(&id2, was, talks0, cx).left(wide * (dir * gone)));
            } else if side != side0 {
                // the chat stays; the part next to it changes
                side_x = if side0.is_some() { lw * (dir * away) } else { lw * -away };
                let w = wide * (1. - self.chat_w);
                if let Some(m) = side0 { out_side = Some(self.leaving(&id2, m, false, cx).w(w).left(if side.is_some() { w * (dir * gone) } else { w * gone })); }
            } else {
                // the terminal stays; the chat comes or goes
                let w = wide * self.chat_w;
                if talks { talk_x = w * away } else { out_talk = Some(self.leaving(&id2, Mode::Chat, true, cx).w(w).left(wide - w * away).border_l_1().border_color(theme::line())); }
            }
        }
        let cover_talk = !matches!(side, Some(Mode::Terminal)) && !has_text;
        let (cover_side, cover_talk) = if cover_talk { (None, cover) } else if side == Some(Mode::Terminal) { (cover, None) } else { (None, None) };
        // two parts taking turns stay on their side of the divider
        let out_left = if side.is_some() { out_side.take() } else { None };
        let left = side.map(|m| div().relative().h_full().min_w_0().flex_1().overflow_hidden()
            .child(div().relative().left(side_x).size_full().map(|d| if m == Mode::Code { d.child(files) } else { d.child(term) }).children(cover_side)).children(out_left));
        let right = talks.then(|| div().relative().h_full().left(talk_x).map(|d| if side.is_some() { d.flex_none().w(relative(self.chat_w)).border_l_1().border_color(theme::line()) } else { d.flex_1().min_w_0() })
            .child(talk(self, cover_talk, cx))
            .children(side.map(|_| div().id("split-grip").absolute().top_0().left(px(-4.)).w(px(8.)).h_full().cursor_col_resize().on_mouse_down(MouseButton::Left, cx.listener(|t, _, _, cx| { t.drag = Some(Drag::Split); cx.notify(); })))));
        // a session from the list is held over it
        let landing = self.held.clone().filter(|_| self.over_chat && cx.has_active_drag()).map(|h| {
            let no = self.cant_attach(&h);
            div().id("landing").absolute().inset_0().occlude().p(px(14.)).bg(theme::void().opacity(0.8)).on_drop(cx.listener(|t, c: &Carried, _, cx| t.attach_session(c, cx)))
                .child(div().size_full().rounded(px(6.)).border_2().border_color(if no.is_some() { theme::line2() } else { theme::accent() }).flex().flex_col().items_center().justify_center().gap(px(12.))
                    .child(Self::icon("chat", 26., if no.is_some() { theme::t4() } else { theme::accent() }))
                    .child(div().heading(px(22.)).text_color(if no.is_some() { theme::t3() } else { theme::t1() }).child(theme::up(no.unwrap_or("Attach this session")))))
        });
        let body = div().relative().left(page_x).size_full().flex().children(left).children(right);
        div().size_full().flex().flex_col().child(head).child(div().relative().flex_1().min_h_0().overflow_hidden().border_t_1().border_color(theme::line())
            .on_drag_move::<Carried>(cx.listener(|t, e: &DragMoveEvent<Carried>, _, cx| { let o = e.bounds.contains(&e.event.position); if o != t.over_chat { t.over_chat = o; cx.notify(); } }))
            .children(out_page).child(body).children(out_side).children(out_talk).children(landing)).into_any_element()
    }
    /// A page, or the part of one, that is sliding out: only to look at.
    /// What slides out. `talks`: with its chat; without when the chat stays on screen, since one list can't be laid out at two widths at once.
    fn leaving(&self, id: &str, mode: Mode, talks: bool, cx: &App) -> Stateful<Div> {
        let d = div().id("leaving").absolute().top_0().w_full().h_full().bg(theme::void()).flex().overflow_hidden();
        let Some(o) = self.open.get(id) else { return d };
        let side = mode.panes().0;
        let chat = || div().size_full().flex().flex_col().child(div().flex_1().min_h_0().children(self.chat_of(id)))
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
        if let Some(r) = &self.reading { let me = cx.entity(); v.push(r.view(move |_, cx| me.update(cx, |t, cx| { t.reading = None; cx.notify(); }))); }
        if let Some(p) = self.watch.clone() {
            v.push(div().id("watch").absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.85)).flex().items_center().justify_center().on_click(cx.listener(|t, _, _, cx| t.unwatch(cx)))
                .child(div().id("watched").on_click(|_, _, cx| cx.stop_propagation()).child(p))
                .child(div().id("unwatch").absolute().top(px(20.)).right(px(20.)).size(px(36.)).flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().hover(|s| s.bg(white().opacity(0.12))).child(svg().path("ui/x.svg").size(px(18.)).text_color(white())).on_click(cx.listener(|t, _, _, cx| t.unwatch(cx)))).into_any_element());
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
/// The view of a session you have not picked one for: what Settings says, else the terminal.
fn opens_in(look: &Value) -> Mode { mode_of(look["openIn"].as_str()).unwrap_or(Mode::Terminal) }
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
    let own = s.runtime == "claude" && !s.shell;
    m = m.separator().item(item("Rename", me, id, |t, id, w, cx| t.start_rename(id, w, cx)))
        .item(item(if s.pinned { "Unpin" } else { "Pin" }, me, id, |t, id, _, cx| t.act("toggle-star", vec![json!(id)], cx)))
        .item(item("Archive", me, id, |t, id, _, cx| { t.act("archive-session", vec![json!(id), json!(1)], cx); t.say("Archived", cx); }));
    if own { m = m.item(item("Move to another folder…", me, id, |t, id, w, cx| t.move_browse(id, w, cx))); }
    m.separator().item(item("Open folder location", me, &s.dir, |_, d, _, cx| ask(cx, "open-path", vec![json!(d)]).detach()))
        .item(item("Copy session ID", me, id, |t, id, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(id)); t.say("Session ID copied", cx); }))
        .separator().item(item("Delete session", me, id, |t, id, _, cx| {
            let running = t.live.contains(&id);
            let name = t.find(&id).map(|s| s.title.chars().take(60).collect::<String>()).unwrap_or_default();
            t.confirm("Delete this session?", format!("\"{name}\" goes to the {BIN}.{}", if running { " It is still running and will be stopped first." } else { "" }), if running { "Stop and delete" } else { "Delete" }, move |t, w, cx| t.delete(vec![id], w, cx), cx);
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
                t.confirm(format!("Delete {} session{}?", all.len(), if all.len() == 1 { "" } else { "s" }), format!("Everything in \"{name}\" goes to the {BIN}.{}", if run > 0 { format!(" {run} still running will be stopped first.") } else { String::new() }), "Delete all", move |t, w, cx| t.delete(all, w, cx), cx);
            });
        }))
}

impl Render for Relay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.win_w = window.viewport_size().width;
        self.win_h = window.viewport_size().height;
        let id = self.active.clone().filter(|a| self.open.contains_key(a));
        let now = id.clone().map(|i| { let shell = self.open[&i].sess.shell; (i, if shell { Mode::Terminal } else { self.mode() }) });
        self.swiping(now, window, cx);
        if let Some(i) = &id { self.trail.seen(&(i.clone(), self.own_mode())); }
        // another session: its whole page pushes the old one out
        let (mut main_x, mut old) = (px(0.), None);
        if let Some(w) = self.swipe.as_ref().filter(|w| !w.from.as_ref().is_some_and(|f| Some(&f.0) == id.as_ref())) {
            let wide = self.win_w - self.side_w;
            main_x = wide * (w.dir * w.away());
            old = w.from.as_ref().and_then(|(i, m)| self.open.get(i).map(|o| (i, *m, o))).map(|(i, m, o)| div().absolute().top_0().left(wide * (w.dir * (w.away() - 1.))).size_full().flex().flex_col()
                .child(div().flex_none().h(px(90.)).px(px(24.)).flex().items_center().child(div().min_w_0().child(div().truncate().heading(px(28.)).text_color(theme::t1()).child(theme::up(&o.sess.title))).child(div().pt(px(4.)).label(px(15.)).text_color(theme::t3()).child(theme::up(&last_seg(&o.sess.dir))))))
                .child(div().relative().flex_1().min_h_0().border_t_1().border_color(theme::line()).child(self.leaving(i, m, m.panes().1, cx))));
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
        // under a window manager that draws its own buttons there are none of ours
        let ours = !cfg!(target_os = "macos") && (cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. }));
        let win = |id: &'static str, icon: &'static str, area: WindowControlArea| div().id(id).w(px(56.)).h_full().flex().items_center().justify_center().window_control_area(area).hover(move |s| s.bg(if icon == "close" { theme::danger() } else { theme::plate2() })).child(Self::icon(icon, 16., theme::t2()))
            .when(cfg!(target_os = "linux"), |d| d.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(move |_, window, _| match id { "min" => window.minimize_window(), "max" => window.zoom_window(), _ => window.remove_window() }));
        // the Mac's own three buttons are at the left
        let lights = if cfg!(target_os = "macos") && !window.is_fullscreen() { px(92.) } else { px(24.) };
        div().relative().size_full().flex().flex_col().bg(theme::void()).font_family(theme::body()).text_size(px(16.)).text_color(theme::t2())
            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, window, cx| {
                let Some(d) = t.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) { t.drag = None; t.save_prefs(cx); return; }
                let w = window.viewport_size().width;
                match d { Drag::Side => t.side_w = e.position.x.clamp(px(240.), px(560.)), Drag::Split => t.chat_w = ((w - e.position.x) / (w - t.side_w)).clamp(0.2, 0.75) }
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, cx| if t.drag.take().is_some() { t.save_prefs(cx); }))
            .child({
                let me = cx.entity();
                // wherever the pointer is, also over the terminal and what lies on top
                canvas(|_, _, _| {}, move |_, _, window, _| window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| if let (DispatchPhase::Capture, MouseButton::Navigate(d)) = (phase, e.button) {
                    cx.stop_propagation();
                    me.update(cx, |t, cx| t.walk(d == NavigationDirection::Back, window, cx));
                })).absolute().size_0()
            })
            .on_drop(cx.listener(|t, p: &ExternalPaths, _, cx| t.attach(p.paths().iter().map(|p| p.to_string_lossy().into_owned()).collect(), cx)))
            .child(div().flex_none().h(px(44.)).flex().items_center().border_b_1().border_color(theme::line())
                .child(div().id("bar").flex_1().h_full().flex().items_center().gap(px(10.)).pl(lights).window_control_area(WindowControlArea::Drag)
                    .when(!cfg!(windows), |d| d
                        .on_mouse_down(MouseButton::Left, cx.listener(|t, _, _, _| t.bar_held = true))
                        .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, _| t.bar_held = false))
                        .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, window, _| if std::mem::take(&mut t.bar_held) && e.pressed_button == Some(MouseButton::Left) { window.start_window_move(); }))
                        .on_click(|e, window, _| if e.click_count() == 2 { if cfg!(target_os = "macos") { window.titlebar_double_click() } else { window.zoom_window() } })).child(Self::icon("mark", 20., theme::accent())).child(div().heading(px(20.)).text_color(theme::t1()).child(theme::up("Relay"))))
                .children(ours.then(|| div().h_full().flex().child(win("min", "min", WindowControlArea::Min)).child(win("max", if window.is_maximized() { "restore" } else { "max" }, WindowControlArea::Max)).child(win("close", "close", WindowControlArea::Close)))))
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
    fn running_sessions_list() {
        assert_eq!(ids_of(&json!(["a", 1, "b"])), ["a", "b"]);
        assert!(ids_of(&Value::Null).is_empty());
        assert_eq!(mode_opts(Some("Auto"))["permissionMode"], "auto");
        assert!(mode_opts(None).is_empty() && mode_opts(Some("Bypass")).is_empty());
        assert!(!relay_runs(0) && !relay_runs(4), "only another Relay counts");
    }
    #[test]
    fn terminal_text_in_the_box() {
        use super::merged;
        let m = |a: &str, b: &str, c: &str| merged(a, b, c);
        assert_eq!(m("", "", "half").as_deref(), Some("half"));
        assert_eq!(m("half", "half", "half more").as_deref(), Some("half more"));
        assert_eq!(m("mine\nhalf", "half", "").as_deref(), Some("mine"));
        // changed here: kept, also when the terminal is emptied
        assert_eq!(m("half, and more", "half", ""), None);
        assert_eq!(m("mine", "", "half").as_deref(), Some("mine\nhalf"));
        assert_eq!(m("", "half", ""), None);
    }
    #[test]
    fn sessions_stay_where_you_put_them() {
        let v = |s: &str| s.chars().map(|c| c.to_string()).collect::<Vec<_>>();
        let mut ids = v("abcd");
        put_at(&mut ids, "a", 3); assert_eq!(ids, v("bcad"));
        put_at(&mut ids, "d", 0); assert_eq!(ids, v("dbca"));
        put_at(&mut ids, "d", 0); put_at(&mut ids, "d", 1); assert_eq!(ids, v("dbca"));
        put_at(&mut ids, "x", 9); assert_eq!(ids, v("dbcax"));
        put_at(&mut ids, "y", 1); assert_eq!(ids, v("dybcax"));
        // b was used last and n is new: b keeps its place, n goes on top
        let mut now = v("nbacd");
        arrange(&mut now, &ids, |s| s);
        assert_eq!(now, v("ndbca"));
    }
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
        assert!(opens_in(&Value::Null) == Mode::Terminal && opens_in(&json!({ "openIn": "split" })) == Mode::Split && opens_in(&json!({ "openIn": "chat" })) == Mode::Chat);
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
        let ask = "Switch model?\nYour next response will be slower and use more tokens\n❯ 1. Yes, switch to Fable\n  2. No, go back\nEnter to confirm · Esc to cancel";
        // a project moved past one that is not shown at the moment
        let s = |t: &str| t.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(keep_hidden(s("c a d"), &s("a b c d")), s("c a b d"));
        assert_eq!(keep_hidden(s("b a"), &[]), s("b a"));
        assert_eq!(keep_hidden(s("c b"), &s("a b c")), s("a c b"));
        assert_eq!(switch_ask(&v(ask)), Some(true));
        assert_eq!(switch_ask(&v(&ask.replace("❯ 1.", "  1.").replace("  2.", "❯ 2."))), Some(false));
        assert_eq!(switch_ask(&v("Switch model?\n────────────\n❯ \n────────────\n  ? for shortcuts")), None);
        assert_eq!(screen_state(&v("Do you trust?\n❯ No, exit\n  Yes\nenter to confirm · esc to cancel")), Screen::Asking);
        assert!(is_rule(&format!("{} My session ─", "─".repeat(40))));
        assert!(!is_rule("── a sentence with a dash in front of it"));
    }
}
