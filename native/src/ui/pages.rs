// The pages over the window: Settings, plugins, skills, commands, MCP servers, hooks,
// Claude's instruction files, plans and stats. app.rs opens it and carries out its events.
use super::backend::ask;
use super::theme::{self, Heading};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_component::text::TextView;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab { Settings, Projects, Plugins, Browse, Skills, Commands, Mcp, Hooks, Files, Plans, Archived, Stats }
const TABS: &[(Tab, &str, &str)] = &[
    (Tab::Settings, "Settings", "gear"), (Tab::Plugins, "Skills & plugins", "plug"), (Tab::Mcp, "MCPs", "tool"), (Tab::Hooks, "Hooks", "hook"),
    (Tab::Plans, "Plans", "plan"), (Tab::Files, "Agent files", "agent"), (Tab::Archived, "Archived", "archive"), (Tab::Stats, "Stats", "stats"),
];
/// The views under Skills & plugins.
const KIT: &[(Tab, &str)] = &[(Tab::Plugins, "Installed"), (Tab::Browse, "Browse"), (Tab::Skills, "Skills"), (Tab::Commands, "Commands & agents")];
pub enum PageEvent { Restart(&'static str), Close, Say(String), Put(String), Changed, Session(String), Start { dir: String, project: String, text: String }, Open(String), Look(Value) }
impl EventEmitter<PageEvent> for Pages {}

/// The numbers behind Stats, counted by the window from its session list.
#[derive(Default, Clone)]
pub struct Counts { pub sessions: usize, pub messages: u64, pub days: Vec<(String, usize)>, pub top: Vec<(String, u64)> }

struct Edit { path: String, title: String, state: Entity<EditorState>, saved: String, skill: bool }

pub struct Pages {
    tab: Tab,
    dir: Option<String>,
    counts: Counts,
    global: Value,
    pub look: Value,
    pub(super) project: Option<String>,
    pub(super) data: HashMap<&'static str, Value>,
    loading: HashMap<&'static str, u32>,
    /// the button that was pressed once and asks "Sure?"
    armed: Option<(String, Instant)>,
    working: Option<String>,
    edit: Option<Edit>,
    plan: Option<(String, String)>,
    scope: &'static str,
    event: &'static str,
    fonts: Option<Vec<String>>,
    pub update: Value,
    q: Entity<InputState>,
    pub(super) name: Entity<InputState>,
    pub(super) value: Entity<InputState>,
    extra: Entity<InputState>,
    color: Entity<InputState>,
    pub focus: FocusHandle,
    _subs: Vec<Subscription>,
}

const MODELS: &[(&str, &str)] = &[("", "Default"), ("fable", "Fable"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];
const EFFORTS: &[(&str, &str)] = &[("", "Default"), ("low", "Low"), ("medium", "Medium"), ("high", "High"), ("xhigh", "X-High"), ("max", "Max")];
const PERMS: &[(&str, &str)] = &[("", "Manual"), ("acceptEdits", "Edits"), ("plan", "Plan"), ("auto", "Auto"), ("bypassPermissions", "Bypass")];
/// (event, in words, whether it can be limited to some tools)
const EVENTS: &[(&str, &str, bool)] = &[
    ("PreToolUse", "Before a tool runs", true), ("PostToolUse", "After a tool runs", true), ("UserPromptSubmit", "When you send a message", false), ("Stop", "When Claude finishes replying", false),
    ("SubagentStop", "When an agent finishes", false), ("Notification", "When Claude needs you", false), ("SessionStart", "When a session starts", false), ("SessionEnd", "When a session ends", false), ("PreCompact", "Before compacting", false),
];

pub(super) fn s<'a>(v: &'a Value, k: &str) -> &'a str { v[k].as_str().unwrap_or("") }
fn short(n: u64) -> String { match n { 0..=999 => n.to_string(), 1_000..=999_999 => format!("{}K", (n + 500) / 1000), _ => format!("{:.1}M", n as f64 / 1e6).replace(".0M", "M") } }
/// The whole global settings with one choice changed, as the backend stores it.
pub fn with_choice(global: &Value, k: &str, v: &str) -> Value {
    let mut m = global.as_object().cloned().unwrap_or_else(Map::new);
    if k == "permissionMode" { m.insert(k.into(), if v.is_empty() { Value::Null } else { json!(v) }); m.insert("dangerouslySkipPermissions".into(), json!(v == "bypassPermissions")); } else { m.insert(k.into(), json!(v)); }
    Value::Object(m)
}
pub fn choice(global: &Value, k: &str) -> String {
    if k == "permissionMode" { if global["dangerouslySkipPermissions"].as_bool() == Some(true) { return "bypassPermissions".into(); } if s(global, k) == "default" { return String::new(); } }
    s(global, k).into()
}
/// Plugins to browse: matching the search, most installed first.
fn browse<'a>(all: &'a Value, q: &str) -> Vec<&'a Value> {
    let q = q.trim().to_lowercase();
    let mut v: Vec<&Value> = all["available"].as_array().into_iter().flatten().filter(|x| q.is_empty() || s(x, "name").to_lowercase().contains(&q) || s(x, "description").to_lowercase().contains(&q)).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x["installCount"].as_u64().unwrap_or(0)));
    v
}

impl Pages {
    pub fn new(tab: Tab, dir: Option<String>, look: Value, counts: Counts, update: Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut input = |p: &'static str, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(p));
        let (q, name, value, extra, color) = (input("Search", cx), input("name", cx), input("", cx), input("", cx), input("#b4f02a", cx));
        let subs = vec![
            cx.subscribe(&q, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&color, |t, c, e: &InputEvent, cx| if matches!(e, InputEvent::Change) {
                let v = c.read(cx).value().to_string();
                if theme::hex(&v).is_some() { t.look["theme"] = json!("custom"); t.set_look("themeColor", &v, cx); }
            }),
        ];
        let mut me = Self {
            tab, dir, counts, global: Value::Null, look: if look.is_object() { look } else { json!({}) }, project: None, data: HashMap::new(), loading: HashMap::new(), armed: None, working: None, edit: None, plan: None, scope: "user", event: "PreToolUse",
            fonts: None, update, q, name, value, extra, color, focus: cx.focus_handle(), _subs: subs,
        };
        me.go(tab, window, cx);
        me
    }
    pub fn go(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        (self.edit, self.plan, self.armed, self.project) = (None, None, None, None);
        for i in [&self.q, &self.name, &self.value, &self.extra] { i.clone().update(cx, |i, cx| i.set_value("", window, cx)); }
        let (n, v, e) = match tab { Tab::Mcp => ("Name", "Command (npx some-mcp) or URL", "Env: KEY=value; KEY2=value"), Tab::Hooks => ("", "Command to run", "Tools (Bash or Edit|Write), blank = all"), Tab::Projects => ("Project name", "Something to do", ""), Tab::Browse => ("", "owner/repo or URL", ""), _ => ("new-name", "", "") };
        for (i, p) in [(&self.name, n), (&self.value, v), (&self.extra, e)] { i.clone().update(cx, |i, cx| i.set_placeholder(p, window, cx)); }
        self.load(false, cx);
        cx.notify();
    }
    fn load(&mut self, fresh: bool, cx: &mut Context<Self>) {
        let dir = json!(self.dir);
        match self.tab {
            Tab::Settings => { self.get("get-setting", vec![json!("global")], true, cx); }
            Tab::Plugins | Tab::Browse => self.get("rl-plugins", vec![], fresh, cx),
            Tab::Skills => self.get("rl-skills", vec![], true, cx),
            Tab::Commands => self.get("rl-cmds", vec![Value::Null], true, cx),
            Tab::Mcp => { self.get("rl-mcps", vec![dir.clone()], true, cx); self.get("rl-mcp-list", vec![dir], fresh, cx); }
            Tab::Hooks => self.get("rl-hooks", vec![], true, cx),
            Tab::Files => self.get("get-memories", vec![], true, cx),
            Tab::Plans => self.get("get-plans", vec![], true, cx),
            Tab::Archived => self.get("get-projects", vec![json!(true)], true, cx),
            Tab::Projects => { self.get("get-project-tree", vec![json!(false)], true, cx); if let Some(id) = self.project.clone() { self.get("get-project-plan", vec![json!(id)], true, cx); } }
            Tab::Stats => {}
        }
    }
    /// Reads a list for the page; slow ones (they run Claude) are kept until something changes.
    pub(super) fn get(&mut self, ch: &'static str, args: Vec<Value>, fresh: bool, cx: &mut Context<Self>) {
        if !fresh && (self.data.contains_key(ch) || self.loading.contains_key(ch)) { return; }
        let n = self.loading.get(ch).map_or(1, |n| n + 1);
        self.loading.insert(ch, n);
        let job = ask(cx, ch, args);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                if t.loading.get(ch) != Some(&n) { return; } // a newer read is on its way
                t.loading.remove(ch);
                if ch == "get-setting" { t.global = r } else { t.data.insert(ch, r); }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn say(&self, t: impl Into<String>, cx: &mut Context<Self>) { cx.emit(PageEvent::Say(t.into())); }
    /// Runs a change, says how it went and reads the page again.
    pub(super) fn act(&mut self, key: String, ch: &'static str, args: Vec<Value>, done: &'static str, cx: &mut Context<Self>) {
        if self.working.is_some() { return; }
        self.working = Some(key);
        let job = ask(cx, ch, args);
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                t.working = None;
                if r.is_null() || !s(&r, "error").is_empty() || r["ok"].as_bool() == Some(false) {
                    let e = s(&r, "error").lines().last().unwrap_or("").chars().take(120).collect::<String>();
                    t.say(if e.is_empty() { "That did not work".to_string() } else { e }, cx);
                } else {
                    t.say(done, cx);
                    if let Some(f) = r["file"].as_str() { cx.emit(PageEvent::Open(f.into())); }
                    t.load(true, cx);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    /// True on the second press within four seconds.
    pub(super) fn sure(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.armed.take().is_some_and(|(k, at)| k == key && at.elapsed() < Duration::from_secs(4)) { return true; }
        self.armed = Some((key.into(), Instant::now()));
        cx.spawn(async move |this, cx| { cx.background_executor().timer(Duration::from_millis(4100)).await; let _ = this.update(cx, |t, cx| if t.armed.as_ref().is_some_and(|a| a.1.elapsed() >= Duration::from_secs(4)) { t.armed = None; cx.notify(); }); }).detach();
        cx.notify();
        false
    }
    pub(super) fn is_armed(&self, key: &str) -> bool { self.armed.as_ref().is_some_and(|a| a.0 == key) }

    // ---------------------------------------------------------------- choices
    fn set_look(&mut self, k: &str, v: &str, cx: &mut Context<Self>) {
        self.look[k] = json!(v);
        theme::set(&self.look, cx);
        ask(cx, "set-setting", vec![json!("nativeLook"), self.look.clone()]).detach();
        cx.emit(PageEvent::Look(self.look.clone()));
        cx.notify();
    }
    fn set_global(&mut self, k: &'static str, v: &'static str, cx: &mut Context<Self>) {
        // read again first: another window or the session itself may have changed something else
        let job = ask(cx, "get-setting", vec![json!("global")]);
        cx.spawn(async move |this, cx| {
            let now = job.await;
            let _ = this.update(cx, |t, cx| {
                t.global = with_choice(&now, k, v);
                ask(cx, "set-setting", vec![json!("global"), t.global.clone()]).detach();
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn edit_file(&mut self, path: String, title: String, skill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let job = if skill { ask(cx, "rl-read-skill", vec![json!(path)]) } else { ask(cx, "rl-read-md", vec![json!(path)]) };
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let _ = this.update_in(cx, |t, window, cx| {
                let Some(text) = r["text"].as_str().map(String::from) else { return t.say(if s(&r, "error").is_empty() { "Could not read this file" } else { s(&r, "error") }, cx) };
                let state = cx.new(|cx| EditorState::new(window, cx).language("markdown").soft_wrap(true).default_value(text.clone()));
                cx.observe(&state, |_, _, cx| cx.notify()).detach();
                t.edit = Some(Edit { path, title, state, saved: text, skill });
                cx.notify();
            });
        }).detach();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.edit else { return };
        let text = e.state.read(cx).value().to_string();
        if text == e.saved { return; }
        let (path, job) = (e.path.clone(), ask(cx, if e.skill { "rl-write-skill" } else { "save-memory" }, vec![json!(e.path), json!(text)]));
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                if r["ok"].as_bool() != Some(true) { return t.say(format!("Could not save. {}", s(&r, "error")), cx); }
                if let Some(e) = t.edit.as_mut().filter(|e| e.path == path) { e.saved = text; }
                t.say("Saved", cx);
                cx.notify();
            });
        }).detach();
    }
    fn unsaved(&self, cx: &App) -> bool { self.edit.as_ref().is_some_and(|e| *e.state.read(cx).value() != *e.saved) }
    /// Leaving an edited file asks once.
    fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.unsaved(cx) || self.sure("leave", cx) { return true; }
        self.say("Not saved yet. Press again to leave without saving", cx);
        false
    }
    pub fn close(&mut self, cx: &mut Context<Self>) { if self.leave(cx) { cx.emit(PageEvent::Close); } }
    fn list_fonts(&mut self, cx: &mut Context<Self>) {
        if self.fonts.is_none() { let mut f = cx.text_system().all_font_names(); f.sort(); f.dedup(); f.retain(|n| !n.starts_with(['.', '@'])); self.fonts = Some(f); }
    }

    // ---------------------------------------------------------------- parts
    pub(super) fn button(id: impl Into<ElementId>, label: &str, strong: bool) -> Stateful<Div> {
        div().id(id).flex_none().h(px(32.)).px(px(12.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD)
            .when(strong, |d| d.bg(theme::paper()).text_color(theme::ink())).when(!strong, |d| d.bg(theme::plate2()).text_color(theme::t2()).hover(|s| s.bg(theme::plate3()).text_color(theme::t1()))).child(label.to_string())
    }
    pub(super) fn field(i: &Entity<InputState>) -> Div { div().h(px(36.)).px(px(4.)).flex().items_center().rounded(px(5.)).bg(theme::inset()).border_1().border_color(theme::line()).child(div().flex_1().min_w_0().child(Input::new(i).appearance(false).bordered(false))) }
    fn switch(id: impl Into<ElementId>, on: bool) -> Stateful<Div> {
        div().id(id).flex_none().w(px(40.)).h(px(22.)).p(px(3.)).rounded(px(11.)).cursor_pointer().bg(if on { theme::accent() } else { theme::plate3() }).flex().when(on, |d| d.justify_end()).child(div().size(px(16.)).rounded(px(8.)).bg(if on { theme::on_accent() } else { theme::t3() }))
    }
    pub(super) fn group(name: &str) -> Div { div().pt(px(22.)).pb(px(6.)).label(px(16.)).text_color(theme::t4()).child(theme::up(name)) }
    pub(super) fn note(t: impl Into<SharedString>) -> Div { div().py(px(8.)).text_size(px(15.)).text_color(theme::t3()).child(t.into()) }
    pub(super) fn row(name: String, tag: String, text: String, acts: Vec<AnyElement>) -> Div {
        div().py(px(11.)).border_b_1().border_color(theme::line()).flex().items_center().gap(px(16.))
            .child(div().flex_1().min_w_0().child(div().flex().items_baseline().gap(px(10.)).child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_color(theme::t1()).child(name)).child(div().flex_none().text_size(px(14.)).text_color(theme::t4()).child(tag)))
                .children((!text.is_empty()).then(|| div().pt(px(2.)).text_size(px(15.)).line_height(px(20.)).text_color(theme::t3()).line_clamp(2).child(text))))
            .child(div().flex_none().flex().items_center().gap(px(8.)).children(acts))
    }
    fn option(name: &str, text: &str, control: impl IntoElement) -> Div {
        div().py(px(12.)).border_b_1().border_color(theme::line()).flex().flex_wrap().items_center().gap(px(12.))
            .child(div().flex_1().min_w(px(260.)).child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::t1()).child(name.to_string())).child(div().text_size(px(15.)).line_height(px(20.)).text_color(theme::t3()).child(text.to_string()))).child(control)
    }
    fn seg(&self, k: &'static str, list: &[(&'static str, &'static str)], now: &str, global: bool, cx: &Context<Self>) -> Div {
        div().flex_none().flex().p(px(3.)).rounded(px(6.)).bg(theme::inset()).border_1().border_color(theme::line()).children(list.iter().map(|&(v, l)| {
            let on = v == now;
            div().id(SharedString::from(format!("{k}-{v}"))).h(px(28.)).px(px(12.)).flex().items_center().rounded(px(4.)).cursor_pointer().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).when(on, |d| d.bg(theme::paper()).text_color(theme::ink())).when(!on, |d| d.text_color(theme::t3()).hover(|s| s.text_color(theme::t1())))
                .child(l).on_click(cx.listener(move |t, _, _, cx| if global { t.set_global(k, v, cx) } else { t.set_look(k, v, cx) }))
        }))
    }

    // ---------------------------------------------------------------- pages
    fn settings(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let upd = choice(&self.global, "autoUpdate");
        let g = |k: &str| choice(&self.global, k);
        let l = |k: &str, d: &str| { let v = s(&self.look, k); if v.is_empty() { d.to_string() } else { v.to_string() } };
        let font = l("font", "hud");
        let hand = cx.text_system().all_font_names().iter().any(|f| f == theme::HAND);
        let accent = l("theme", "lime"); let reopen = l("reopen", "");
        let mut v = vec![
            Self::group("New sessions").into_any_element(),
            Self::option("Model", "Which Claude new sessions start with.", self.seg("model", MODELS, &g("model"), true, cx)).into_any_element(),
            Self::option("Effort", "How hard Claude thinks before answering.", self.seg("effort", EFFORTS, &g("effort"), true, cx)).into_any_element(),
            Self::option("Permissions", "What Claude may do without asking first.", self.seg("permissionMode", PERMS, &g("permissionMode"), true, cx)).into_any_element(),
            Self::option("Remote Control", "Always on lets you pick up new sessions from the Claude app on your phone.", self.seg("remoteControl", &[("", "Off"), ("on", "Always on")], &g("remoteControl"), true, cx)).into_any_element(),
            Self::option("Review edits", "Claude shows each edit in the Code view and waits for you to accept it.", self.seg("reviewEdits", &[("", "Off"), ("on", "On")], &g("reviewEdits"), true, cx)).into_any_element(),
            Self::group("Reading").into_any_element(),
            Self::option("Open sessions in", "Chat reads like a conversation. Terminal shows the raw screen.", self.seg("openIn", &[("chat", "Chat"), ("terminal", "Terminal"), ("split", "Split")], &l("openIn", "terminal"), false, cx)).into_any_element(),
            Self::option("Text size", "Size of chat messages.", self.seg("size", &[("s", "Small"), ("m", "Medium"), ("l", "Large")], &l("size", "m"), false, cx)).into_any_element(),
            Self::option("File links", "What happens when you click a file name in the chat.", self.seg("fileOpen", &[("editor", "In Relay"), ("app", "Default app")], &l("fileOpen", "editor"), false, cx)).into_any_element(),
            Self::group("Look").into_any_element(),
            Self::option("Mode", if cfg!(windows) { "Match Windows follows your system setting." } else { "Match system follows your system setting." }, self.seg("mode", &[("dark", "Dark"), ("dgrey", "Dark grey"), ("grey", "Grey"), ("light", "Light"), ("system", if cfg!(windows) { "Match Windows" } else { "Match system" })], &l("mode", "dark"), false, cx)).into_any_element(),
            Self::option("Accent colour", "Used for status, buttons and highlights.", div().flex().items_center().gap(px(8.)).children(theme::ACCENTS.iter().map(|&(id, name, c)| {
                div().id(name).size(px(28.)).rounded(px(6.)).cursor_pointer().border_2().border_color(if accent == id { theme::t1() } else { hsla(0., 0., 0., 0.) }).p(px(3.)).child(div().size_full().rounded(px(3.)).bg(rgb(c))).on_click(cx.listener(move |t, _, _, cx| t.set_look("theme", id, cx)))
            })).child(Self::field(&self.color).w(px(110.)).when(accent == "custom", |d| d.border_color(theme::t1())))).into_any_element(),
            Self::option("Font style", "Bold is the sharp, slanted look. Clean is calmer. Or use any font on this PC.", self.seg("font", if hand { &[("hud", "Bold"), ("clean", "Clean"), ("hand", "Handwriting"), ("custom", "Your font")] } else { &[("hud", "Bold"), ("clean", "Clean"), ("custom", "Your font")] }, &font, false, cx)).into_any_element(),
        ];
        if font == "custom" {
            self.list_fonts(cx);
            let q = self.q.read(cx).value().trim().to_lowercase();
            let now = s(&self.look, "fontName").to_string();
            let hits: Vec<String> = self.fonts.iter().flatten().filter(|f| q.is_empty() || f.to_lowercase().contains(&q)).take(60).cloned().collect();
            v.push(div().py(px(12.)).border_b_1().border_color(theme::line()).child(Self::field(&self.q)).child(div().id("fonts").mt(px(8.)).h(px(200.)).overflow_y_scroll().children(hits.into_iter().map(|f| {
                let on = f == now;
                div().id(SharedString::from(f.clone())).px(px(10.)).py(px(5.)).rounded(px(4.)).cursor_pointer().font_family(f.clone()).when(on, |d| d.bg(theme::plate3()).text_color(theme::t1())).hover(|s| s.bg(theme::plate3())).child(f.clone()).on_click(cx.listener(move |t, _, _, cx| t.set_look("fontName", &f, cx)))
            }))).into_any_element());
        }
        v.push(Self::group("Relay").into_any_element());
        v.push(Self::option("Continue sessions", "When Relay opens or restarts, the sessions that were running start again by themselves.", self.seg("reopen", &[("", "Off"), ("on", "On")], &reopen, false, cx)).into_any_element());
        if crate::m_updater::RUST_BUILD_UPDATES_ENABLED {
            let auto = self.seg("autoUpdate", &[("", "Automatic"), ("off", "Manual")], &upd, true, cx);
            v.push(Self::option("Install updates", "Automatic downloads new versions and installs them when you close Relay.", auto).into_any_element());
            let line = match s(&self.update, "state") { "ready" => format!("{} · {} is ready", env!("CARGO_PKG_VERSION"), s(&self.update, "version")), "loading" => format!("{} · downloading {}%", env!("CARGO_PKG_VERSION"), self.update["percent"].as_f64().unwrap_or(0.).round()), "none" => format!("{} · up to date", env!("CARGO_PKG_VERSION")), "error" => format!("{} · could not check for updates", env!("CARGO_PKG_VERSION")), "in-place" => "A newer one is installed".into(), _ => env!("CARGO_PKG_VERSION").into() };
            let b = if s(&self.update, "state") == "ready" { Self::button("restart-update", "Restart and update", true).on_click(cx.listener(|_, _, _, cx| cx.emit(PageEvent::Restart("updater-install")))) } else { Self::button("check-update", "Check for updates", false).on_click(cx.listener(|_, _, _, cx| ask(cx, "updater-check", vec![]).detach())) };
            v.push(Self::option("Version", &line, b).into_any_element());
            v.push(Self::option("Restart Relay", "Closes Relay and opens it again. Your sessions keep running.", Self::button("restart", "Restart", false).on_click(cx.listener(|_, _, _, cx| cx.emit(PageEvent::Restart("rl-restart"))))).into_any_element());
        } else { v.push(Self::option("Version", &format!("{}. New versions are installed by hand for now.", env!("CARGO_PKG_VERSION")), div()).into_any_element()); }
        v
    }
    fn plugins(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("rl-plugins").cloned().unwrap_or_default();
        if let Some(w) = self.wait("rl-plugins", &d, "Asking Claude for your plugins") { return vec![w]; }
        let mut l: Vec<Value> = d["installed"].as_array().cloned().unwrap_or_default();
        l.sort_by_key(|x| (s(x, "id").ends_with("@builtin"), s(x, "id").to_string()));
        if l.is_empty() { return vec![Self::note("No plugins yet. Look under Find plugins.").into_any_element()]; }
        let mut v = vec![Self::note("Changes apply to sessions you start or resume afterwards.").into_any_element()];
        for x in l {
            let id = s(&x, "id").to_string();
            let (short_id, market) = id.split_once('@').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((id.clone(), String::new()));
            let (built, on) = (market == "builtin", x["enabled"].as_bool() == Some(true));
            let about = Some(s(&x, "summary").to_string()).filter(|t| !t.is_empty()).or_else(|| d["available"].as_array()?.iter().find(|a| s(a, "pluginId") == id).map(|a| s(a, "description").to_string())).unwrap_or_default();
            let key = format!("rm {id}");
            let mut acts = vec![];
            if self.working.as_deref() == Some(id.as_str()) { acts.push(div().text_color(theme::t3()).child("Working…").into_any_element()); }
            else {
                if !built { acts.push(Self::button(SharedString::from(key.clone()), if self.is_armed(&key) { "Remove it?" } else { "Remove" }, false).on_click(cx.listener({ let id = id.clone(); move |t, _, _, cx| if t.sure(&key, cx) { t.act(id.clone(), "rl-plugin", vec![json!("uninstall"), json!(id)], "Plugin removed", cx) } })).into_any_element()); }
                acts.push(Self::switch(SharedString::from(format!("sw {id}")), on).on_click(cx.listener({ let id = id.clone(); move |t, _, _, cx| t.act(id.clone(), "rl-plugin", vec![json!(if on { "disable" } else { "enable" }), json!(id)], if on { "Turned off" } else { "Turned on" }, cx) })).into_any_element());
            }
            let name = Some(s(&x, "displayName").to_string()).filter(|n| !n.is_empty()).unwrap_or(short_id);
            v.push(Self::row(name, if built { "Built into Claude Code".into() } else { market }, about, acts).into_any_element());
        }
        v
    }
    fn browse(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("rl-plugins").cloned().unwrap_or_default();
        if let Some(w) = self.wait("rl-plugins", &d, "Asking Claude for the plugin list") { return vec![w]; }
        let have: std::collections::HashSet<&str> = d["installed"].as_array().into_iter().flatten().map(|x| s(x, "id")).collect();
        let hits = browse(&d, &self.q.read(cx).value());
        let total = hits.len();
        let mut v = vec![div().flex().gap(px(10.)).child(Self::field(&self.q).flex_1()).child(Self::field(&self.value).w(px(240.))).child(Self::button("market", if self.working.as_deref() == Some("market") { "Adding…" } else { "Add marketplace" }, false).h(px(36.)).on_click(cx.listener(|t, _, _, cx| {
            let v = t.value.read(cx).value().trim().to_string();
            if !v.is_empty() { t.act("market".into(), "rl-marketplace-add", vec![json!(v)], "Marketplace added", cx); }
        }))).into_any_element()];
        for x in hits.into_iter().take(60) {
            let id = s(x, "pluginId").to_string();
            let n = x["installCount"].as_u64().unwrap_or(0);
            let act = if have.contains(id.as_str()) { div().text_color(theme::t4()).child("Installed").into_any_element() } else if self.working.as_deref() == Some(id.as_str()) { div().text_color(theme::t3()).child("Installing…").into_any_element() }
                else { Self::button(SharedString::from(id.clone()), "Install", true).on_click(cx.listener(move |t, _, _, cx| t.act(id.clone(), "rl-plugin", vec![json!("install"), json!(id)], "Installed", cx))).into_any_element() };
            v.push(Self::row(s(x, "name").into(), format!("{}{}", s(x, "marketplaceName"), if n > 0 { format!(" · {} installs", short(n)) } else { String::new() }), s(x, "description").into(), vec![act]).into_any_element());
        }
        if total == 0 { v.push(Self::note("No plugin matches.").into_any_element()); }
        if total > 60 { v.push(Self::note(format!("Showing the 60 most installed of {total}. Search to narrow it down.")).into_any_element()); }
        v
    }
    /// Loading or error in place of a list.
    pub(super) fn wait(&self, ch: &'static str, d: &Value, text: &'static str) -> Option<AnyElement> {
        if d.is_null() { return Some(if self.loading.contains_key(ch) { div().py(px(30.)).text_color(theme::t3()).child(text).with_animation("wait", Animation::new(Duration::from_millis(1200)).repeat().with_easing(pulsating_between(0.4, 1.)), |d, t| d.opacity(t)).into_any_element() } else { Self::note("Could not read this list.").into_any_element() }); }
        (!s(d, "error").is_empty()).then(|| Self::note(s(d, "error").to_string()).into_any_element())
    }
    fn library(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let skills = self.tab == Tab::Skills;
        let ch = if skills { "rl-skills" } else { "rl-cmds" };
        let d = self.data.get(ch).cloned().unwrap_or_default();
        if let Some(w) = self.wait(ch, &d, "Reading") { return vec![w]; }
        let all = d.as_array().cloned().unwrap_or_default();
        let new = |id: &'static str, label: &str, ch: &'static str, kind: Option<&'static str>, cx: &mut Context<Self>| Self::button(id, label, true).h(px(36.)).on_click(cx.listener(move |t, _, _, cx| {
            let n = json!(t.name.read(cx).value().trim());
            t.act("new".into(), ch, match kind { Some(k) => vec![json!(k), n], None => vec![n] }, "Created", cx);
        }));
        let mut top = div().flex().gap(px(10.)).child(Self::field(&self.name).w(px(260.)));
        top = if skills { top.child(new("new-skill", "New skill", "rl-skill-new", None, cx)) } else { top.child(new("new-command", "New command", "rl-cmd-new", Some("command"), cx)).child(new("new-agent", "New agent", "rl-cmd-new", Some("agent"), cx)) };
        let mut v = vec![top.into_any_element()];
        type Is = fn(&Value) -> bool;
        let groups: [(&str, &str, Is); 2] = if skills { [("Your skills", "No skills of your own yet.", |x| s(x, "source") == "yours"), ("From plugins", "", |x| s(x, "source") != "yours")] }
            else { [("Commands", "A command is a saved prompt you run with /name.", |x| s(x, "kind") == "command"), ("Agents", "An agent is a specialist Claude can hand work to.", |x| s(x, "kind") == "agent")] };
        for (g, none, is) in groups {
            let l: Vec<&Value> = all.iter().filter(|x| is(x)).collect();
            if l.is_empty() && none.is_empty() { continue; }
            v.push(Self::group(&format!("{g} · {}", l.len())).into_any_element());
            if l.is_empty() { v.push(Self::note(none).into_any_element()); }
            for x in l {
                let (name, file, agent) = (s(x, "name").to_string(), s(x, "file").to_string(), s(x, "kind") == "agent");
                let (n1, f1) = (name.clone(), file.clone());
                let acts = vec![
                    Self::button(SharedString::from(format!("use {file}")), "Use", false).on_click(cx.listener(move |_, _, _, cx| cx.emit(PageEvent::Put(if agent { format!("Use the {n1} agent to ") } else { format!("/{n1} ") })))).into_any_element(),
                    Self::button(SharedString::from(format!("ed {file}")), "Edit", false).on_click(cx.listener({ let name = name.clone(); move |t, _, window, cx| if skills { t.edit_file(f1.clone(), name.clone(), true, window, cx) } else { t.edit_file(f1.clone(), name.clone(), false, window, cx) } })).into_any_element(),
                ];
                v.push(Self::row(if agent { name } else { format!("/{name}") }, x["plugin"].as_str().map(|p| format!("from {p}")).unwrap_or_default(), s(x, "description").into(), acts).into_any_element());
            }
        }
        v
    }
    fn mcp(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let conf = self.data.get("rl-mcps").cloned().unwrap_or_default();
        let health = self.data.get("rl-mcp-list").cloned();
        let has_dir = self.dir.is_some();
        let mut names: Vec<String> = conf.as_array().into_iter().flatten().chain(health.as_ref().and_then(|h| h["list"].as_array()).into_iter().flatten()).map(|x| s(x, "name").to_string()).collect();
        let mut seen = std::collections::HashSet::new();
        names.retain(|n| seen.insert(n.clone()));
        let scope = self.scope;
        let mut v = vec![
            Self::note(match &self.dir { Some(d) => format!("Servers for sessions in {d}. Changes apply to sessions you start or resume afterwards."), None => "Open a session to also see the servers of its folder.".into() }).into_any_element(),
            div().flex().flex_wrap().gap(px(10.)).child(Self::field(&self.name).w(px(140.))).child(Self::field(&self.value).flex_1().min_w(px(240.))).child(Self::field(&self.extra).w(px(230.)))
                .child(div().flex().p(px(3.)).rounded(px(6.)).bg(theme::inset()).children([("user", "All sessions"), ("local", "This folder")].into_iter().filter(|x| has_dir || x.0 == "user").map(|(k, l)| div().id(k).h(px(28.)).px(px(10.)).flex().items_center().rounded(px(4.)).cursor_pointer().text_size(px(15.)).when(scope == k, |d| d.bg(theme::paper()).text_color(theme::ink())).child(l).on_click(cx.listener(move |t, _, _, cx| { t.scope = k; cx.notify(); })))))
                .child(Self::button("add-mcp", if self.working.as_deref() == Some("mcp") { "Adding…" } else { "Add server" }, true).h(px(36.)).on_click(cx.listener(|t, _, _, cx| {
                    let r = |i: &Entity<InputState>| i.read(cx).value().to_string();
                    let spec = json!({ "name": r(&t.name), "value": r(&t.value), "env": r(&t.extra), "scope": t.scope });
                    t.act("mcp".into(), "rl-mcp-add", vec![json!(t.dir), spec], "Server added", cx);
                }))).into_any_element(),
        ];
        if names.is_empty() { v.push(Self::note("No MCP servers yet. A server gives Claude new tools, like a database, a browser or an app.").into_any_element()); }
        for n in names {
            let c = conf.as_array().and_then(|l| l.iter().find(|x| s(x, "name") == n));
            let h = health.as_ref().and_then(|h| h["list"].as_array()).and_then(|l| l.iter().find(|x| s(x, "name") == n));
            let from = match c.map(|c| s(c, "scope")) { Some("user") => "All sessions", Some("local") => "This folder", Some(_) => "Folder .mcp.json", None if n.starts_with("claude.ai ") => "claude.ai connector", None => "From a plugin" };
            let (word, ok) = match (h, health.is_some()) { (Some(h), _) => (s(h, "status").to_string(), h["ok"].as_bool() == Some(true)), (None, false) => ("Checking…".into(), false), _ => ("Not checked".into(), false) };
            let mut acts = vec![div().text_size(px(15.)).text_color(if ok { theme::accent() } else { theme::t3() }).child(word).into_any_element()];
            if let Some(c) = c {
                let (key, sc) = (format!("mcp {n}"), s(c, "scope").to_string());
                acts.push(Self::button(SharedString::from(key.clone()), if self.is_armed(&key) { "Remove it?" } else { "Remove" }, false).on_click(cx.listener({ let n = n.clone(); move |t, _, _, cx| if t.sure(&key, cx) { t.act(key.clone(), "rl-mcp-remove", vec![json!(t.dir), json!(n), json!(sc)], "Server removed", cx) } })).into_any_element());
            }
            v.push(Self::row(n, from.into(), h.map(|h| s(h, "target")).or(c.map(|c| s(c, "type"))).unwrap_or("").into(), acts).into_any_element());
        }
        v
    }
    fn hooks(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("rl-hooks").cloned().unwrap_or_default();
        if let Some(w) = self.wait("rl-hooks", &d, "Reading") { return vec![w]; }
        let list = d["list"].as_array().cloned().unwrap_or_default();
        let tools = EVENTS.iter().any(|e| e.0 == self.event && e.2);
        let ev = self.event;
        let mut v = vec![
            Self::note(format!("Hooks run on your computer with your permissions, in every session you start or resume afterwards.{}", if d["allOff"].as_bool() == Some(true) { " All hooks are switched off in your Claude settings." } else { "" })).into_any_element(),
            div().flex().flex_wrap().gap(px(6.)).children(EVENTS.iter().map(|&(e, l, _)| div().id(e).h(px(30.)).px(px(10.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_size(px(15.)).when(e == ev, |d| d.bg(theme::paper()).text_color(theme::ink())).when(e != ev, |d| d.bg(theme::plate2()).text_color(theme::t2())).child(l).on_click(cx.listener(move |t, _, _, cx| { t.event = e; cx.notify(); })))).into_any_element(),
            div().pt(px(10.)).flex().gap(px(10.)).children(tools.then(|| Self::field(&self.extra).w(px(290.)))).child(Self::field(&self.value).flex_1()).child(Self::button("add-hook", "Add hook", true).h(px(36.)).on_click(cx.listener({ let list = list.clone(); move |t, _, _, cx| {
                let cmd = t.value.read(cx).value().trim().to_string();
                if cmd.is_empty() { return t.say("Type the command to run", cx); }
                let tools = EVENTS.iter().any(|e| e.0 == t.event && e.2);
                let mut l = list.clone();
                l.push(json!({ "event": t.event, "matcher": if tools { t.extra.read(cx).value().trim().to_string() } else { String::new() }, "hook": { "type": "command", "command": cmd }, "on": true }));
                t.act("hook".into(), "rl-hooks-save", vec![json!(l)], "Hook added", cx);
            } }))).into_any_element(),
        ];
        if list.is_empty() { v.push(Self::note("No hooks yet. A hook runs a command when something happens, for example a sound when Claude finishes.").into_any_element()); }
        for (i, x) in list.iter().enumerate() {
            let (hk, on, key) = (&x["hook"], x["on"].as_bool() == Some(true), format!("hook {i}"));
            let text = match s(hk, "type") { "command" => s(hk, "command").to_string(), "prompt" => format!("Prompt: {}", s(hk, "prompt")), t => t.to_string() };
            let when = EVENTS.iter().find(|e| e.0 == s(x, "event")).map_or(s(x, "event"), |e| e.1);
            let acts = vec![
                Self::button(SharedString::from(key.clone()), if self.is_armed(&key) { "Delete it?" } else { "Delete" }, false).on_click(cx.listener({ let list = list.clone(); move |t, _, _, cx| if t.sure(&key, cx) { let mut l = list.clone(); l.remove(i); t.act("hook".into(), "rl-hooks-save", vec![json!(l)], "Hook deleted", cx) } })).into_any_element(),
                Self::switch(("hk", i), on).on_click(cx.listener({ let list = list.clone(); move |t, _, _, cx| { let mut l = list.clone(); l[i]["on"] = json!(!on); t.act("hook".into(), "rl-hooks-save", vec![json!(l)], if on { "Switched off" } else { "Switched on" }, cx) } })).into_any_element(),
            ];
            v.push(Self::row(text, if s(x, "matcher").is_empty() { String::new() } else { format!("only for {}", s(x, "matcher")) }, when.into(), acts).into_any_element());
        }
        v
    }
    fn files(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("get-memories").cloned().unwrap_or_default();
        if let Some(w) = self.wait("get-memories", &d, "Reading") { return vec![w]; }
        let mut v = vec![Self::note("Standing instructions and notes Claude reads.").into_any_element()];
        let mut group = |name: String, files: &Value, cx: &mut Context<Self>| {
            let Some(l) = files.as_array().filter(|l| !l.is_empty()) else { return };
            v.push(Self::group(&name).into_any_element());
            for f in l {
                let (path, n) = (s(f, "filePath").to_string(), s(f, "filename").to_string());
                v.push(Self::row(n.clone(), String::new(), path.clone(), vec![Self::button(SharedString::from(path.clone()), "Edit", false).on_click(cx.listener(move |t, _, window, cx| t.edit_file(path.clone(), n.clone(), false, window, cx))).into_any_element()]).into_any_element());
            }
        };
        group("Everywhere".into(), &d["global"]["files"], cx);
        for p in d["projects"].as_array().into_iter().flatten() { group(Some(s(p, "shortName")).filter(|x| !x.is_empty()).unwrap_or(s(p, "projectPath")).to_string(), &p["files"], cx); }
        if v.len() == 1 { v.push(Self::note("No CLAUDE.md or memory files found.").into_any_element()); }
        v
    }
    fn plans(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("get-plans").cloned().unwrap_or_default();
        if let Some(w) = self.wait("get-plans", &d, "Reading") { return vec![w]; }
        if let Some((name, text)) = &self.plan {
            return vec![Self::button("back", "All plans", false).w(px(90.)).on_click(cx.listener(|t, _, _, cx| { t.plan = None; cx.notify(); })).into_any_element(), div().pt(px(14.)).child(TextView::markdown(SharedString::from(format!("plan {name}")), text.clone()).style(theme::markdown())).into_any_element()];
        }
        let l = d.as_array().cloned().unwrap_or_default();
        if l.is_empty() { return vec![Self::note("No plans yet. When Claude writes a plan in plan mode, it shows up here.").into_any_element()]; }
        l.iter().map(|p| {
            let f = s(p, "filename").to_string();
            Self::row(Some(s(p, "title")).filter(|t| !t.is_empty()).unwrap_or(&f).to_string(), String::new(), f.clone(), vec![Self::button(SharedString::from(f.clone()), "Read", false).on_click(cx.listener(move |_, _, _, cx| {
                let (f, job) = (f.clone(), ask(cx, "read-plan", vec![json!(f)]));
                cx.spawn(async move |this, cx| { let r = job.await; let _ = this.update(cx, |t, cx| { t.plan = Some((f, s(&r, "content").to_string())); cx.notify(); }); }).detach();
            })).into_any_element()]).into_any_element()
        }).collect()
    }
    fn archived(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let d = self.data.get("get-projects").cloned().unwrap_or_default();
        if let Some(w) = self.wait("get-projects", &d, "Reading") { return vec![w]; }
        let mut v = vec![];
        for p in d.as_array().into_iter().flatten() {
            for x in p["sessions"].as_array().into_iter().flatten().filter(|x| x.get("archived").is_some_and(crate::util::truthy)) {
                let id = s(x, "sessionId").to_string();
                v.push(Self::row(super::app::title_of(x), String::new(), s(p, "projectPath").into(), vec![Self::button(SharedString::from(id.clone()), "Restore", false).on_click(cx.listener(move |_, _, _, cx| {
                    let job = ask(cx, "archive-session", vec![json!(id), json!(0)]);
                    cx.spawn(async move |this, cx| { job.await; let _ = this.update(cx, |t, cx| { t.say("Back in the list", cx); cx.emit(PageEvent::Changed); t.load(true, cx); }); }).detach();
                })).into_any_element()]).into_any_element());
            }
        }
        if v.is_empty() { v.push(Self::note("Nothing archived. Right-click a session and pick Archive to tidy the list without deleting anything.").into_any_element()); }
        v
    }
    fn stats(&self) -> Vec<AnyElement> {
        let c = &self.counts;
        let tile = |n: &str, v: String| div().flex_1().p(px(16.)).rounded(px(6.)).bg(theme::plate()).child(div().text_size(px(15.)).text_color(theme::t3()).child(n.to_string())).child(div().heading(px(34.)).text_color(theme::t1()).child(v));
        let max = c.days.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
        let tmax = c.top.first().map_or(1, |t| t.1).max(1) as f32;
        vec![
            div().pt(px(8.)).flex().gap(px(12.)).child(tile("Sessions", c.sessions.to_string())).child(tile("Messages", short(c.messages))).child(tile("Active today", c.days.last().map_or(0, |d| d.1).to_string())).into_any_element(),
            Self::group("Sessions active per day").into_any_element(),
            div().h(px(190.)).flex().items_end().gap(px(8.)).children(c.days.iter().map(|(n, v)| div().flex_1().flex().flex_col().items_center().gap(px(5.)).child(div().text_size(px(14.)).text_color(theme::t3()).child(if *v > 0 { v.to_string() } else { String::new() }))
                .child(div().w_full().h(px((*v as f32 / max * 130.).max(2.))).rounded(px(3.)).bg(if *v > 0 { theme::accent() } else { theme::plate3() })).child(div().text_size(px(14.)).text_color(theme::t4()).child(n.clone())))).into_any_element(),
            Self::group("Busiest folders in the last 14 days").into_any_element(),
            div().flex().flex_col().gap(px(10.)).children(c.top.iter().map(|(n, v)| div().flex().items_center().gap(px(14.)).child(div().w(px(190.)).truncate().child(n.clone())).child(div().flex_1().h(px(8.)).rounded(px(2.)).bg(theme::plate2()).child(div().h_full().rounded(px(2.)).bg(theme::paper()).w(relative(*v as f32 / tmax)))).child(div().w(px(60.)).text_color(theme::t3()).child(short(*v))))).into_any_element(),
        ]
    }
}

impl Render for Pages {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.tab;
        let dirty = self.unsaved(cx);
        let body = if let Some(e) = &self.edit {
            div().flex_1().min_h_0().flex().flex_col().child(div().py(px(10.)).flex().items_center().gap(px(10.)).child(Self::button("back", "Back", false).on_click(cx.listener(|t, _, _, cx| if t.leave(cx) { t.edit = None; cx.notify(); }))).child(div().flex_1().min_w_0().truncate().text_size(px(15.)).text_color(theme::t3()).child(format!("{} · {}", e.title, e.path)))
                .child(Self::button("save", if dirty { "Save" } else { "Saved" }, dirty).on_click(cx.listener(|t, _, _, cx| t.save(cx)))))
                .child(div().flex_1().min_h_0().rounded(px(6.)).bg(theme::inset()).border_1().border_color(theme::line()).child(Editor::new(&e.state).appearance(false).bordered(false).h(relative(1.)))).into_any_element()
        } else {
            let l = match tab { Tab::Settings => self.settings(cx), Tab::Projects => self.projects(cx), Tab::Plugins => self.plugins(cx), Tab::Browse => self.browse(cx), Tab::Skills | Tab::Commands => self.library(cx), Tab::Mcp => self.mcp(cx), Tab::Hooks => self.hooks(cx), Tab::Files => self.files(cx), Tab::Plans => self.plans(cx), Tab::Archived => self.archived(cx), Tab::Stats => self.stats() };
            div().id(("page", tab as usize)).flex_1().min_h_0().overflow_y_scroll().pb(px(24.)).pr(px(14.)).children(l).into_any_element()
        };
        let kit = KIT.iter().any(|k| k.0 == tab);
        // Projects has its own button in the sidebar, so it is a window of its own
        let head = if tab == Tab::Projects { div().flex_1().min_w_0().px(px(6.)).heading(px(26.)).text_color(theme::t1()).child(theme::up("Projects")).into_any_element() } else {
            div().flex_1().min_w_0().flex().child(div().id("page-tabs").min_w_0().overflow_x_scroll().flex().gap(px(2.)).p(px(3.)).rounded(px(8.)).bg(theme::inset()).border_1().border_color(theme::line()).children(TABS.iter().map(|&(id, name, icon)| {
                let on = id == tab || (id == Tab::Plugins && kit);
                div().id(name).flex_none().h(px(32.)).px(px(13.)).flex().items_center().gap(px(8.)).rounded(px(6.)).cursor_pointer().label(px(15.)).map(|d| if on { d.bg(theme::paper()).text_color(theme::ink()) } else { d.text_color(theme::t3()).hover(|s| s.bg(theme::plate3()).text_color(theme::t1())) })
                    .child(svg().path(SharedString::from(format!("ui/{icon}.svg"))).size(px(15.)).flex_none().text_color(if on { theme::ink() } else { theme::t3() })).child(theme::up(name)).on_click(cx.listener(move |t, _, window, cx| if t.leave(cx) { t.go(id, window, cx) }))
            }))).into_any_element()
        };
        let views = (kit && self.edit.is_none()).then(|| div().flex_none().pb(px(12.)).flex().child(div().flex().gap(px(2.)).p(px(3.)).rounded(px(7.)).bg(theme::inset()).border_1().border_color(theme::line()).children(KIT.iter().map(|&(id, name)| {
            let on = id == tab;
            div().id(name).h(px(28.)).px(px(12.)).flex().items_center().rounded(px(5.)).cursor_pointer().font_weight(FontWeight::MEDIUM).map(|d| if on { d.bg(theme::plate3()).text_color(theme::t1()) } else { d.text_color(theme::t3()).hover(|s| s.text_color(theme::t1())) }).child(name)
                .on_click(cx.listener(move |t, _, window, cx| if t.leave(cx) { t.go(id, window, cx) }))
        }))));
        div().absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.6)).flex().items_center().justify_center().p(px(28.))
            .child(div().track_focus(&self.focus).w_full().max_w(px(1080.)).h_full().max_h(px(820.)).rounded(px(8.)).bg(theme::void()).border_1().border_color(theme::line2()).flex().flex_col().overflow_hidden()
                .on_key_down(cx.listener(|t, e: &KeyDownEvent, _, cx| match e.keystroke.key.as_str() { "escape" => t.close(cx), "s" if e.keystroke.modifiers.secondary(cx) => t.save(cx), _ => {} }))
                .child(div().flex_none().px(px(16.)).py(px(12.)).flex().items_center().gap(px(12.)).bg(theme::plate()).border_b_1().border_color(theme::line()).child(head)
                    .child(div().id("x").flex_none().size(px(34.)).flex().items_center().justify_center().rounded(px(5.)).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(svg().path("ui/x.svg").size(px(15.)).text_color(theme::t2())).on_click(cx.listener(|t, _, _, cx| t.close(cx)))))
                .child(div().flex_1().min_h_0().px(px(26.)).pt(px(16.)).flex().flex_col().children(views).child(body)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn choices() {
        let g = json!({ "model": "opus", "hiddenProjects": ["a"] });
        let b = with_choice(&g, "permissionMode", "bypassPermissions");
        assert_eq!((choice(&b, "permissionMode").as_str(), b["hiddenProjects"][0].as_str()), ("bypassPermissions", Some("a")), "everything else stays");
        let m = with_choice(&b, "permissionMode", "");
        assert_eq!((m["permissionMode"].is_null(), m["dangerouslySkipPermissions"].as_bool()), (true, Some(false)));
        assert_eq!(choice(&with_choice(&Value::Null, "model", "haiku"), "model"), "haiku");
    }
    #[test]
    fn finding_plugins() {
        let d = json!({ "available": [{ "name": "a", "description": "Figma", "installCount": 1 }, { "name": "b", "installCount": 9 }] });
        assert_eq!(browse(&d, "").iter().map(|x| s(x, "name")).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(browse(&d, " FIGMA ").len(), 1);
        assert_eq!((short(999), short(1500), short(2_000_000)), ("999".into(), "2K".into(), "2M".into()));
    }
}
