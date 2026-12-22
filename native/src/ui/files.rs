// The Code view of a session: its folder, search, open files and what Claude changed.
use super::backend::ask;
use super::office::{self, Block};
use super::theme::{self, Heading};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::diff::{Diff, DiffFile, DiffState};
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState, Position};
use super::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::RwLock;
use std::time::{Duration, Instant};

/// Folders opened by hand, newest first; the same list for every session.
static RECENT: RwLock<Vec<String>> = RwLock::new(Vec::new());
const RECENTS: usize = 6;
/// A whole path someone typed or pasted, with the line behind it if there is one.
fn typed_path(q: &str) -> Option<(String, Option<u32>)> {
    let q = q.trim().trim_matches('"').trim();
    let b = q.as_bytes();
    let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/');
    let home = q.starts_with("~/") || q.starts_with("~\\");
    if !drive && !home && !(cfg!(not(windows)) && q.starts_with('/')) { return None; }
    let (p, line) = match q.rsplit_once(':') { Some((p, n)) if p.len() > 2 && n.parse::<u32>().is_ok() => (p, n.parse().ok()), _ => (q, None) };
    let p = if home { dirs::home_dir()?.join(&p[2..]).to_string_lossy().into_owned() } else { p.to_string() };
    Some((if cfg!(windows) { p.replace('/', "\\") } else { p }, line))
}

/// What the right-click menu on a path or link does.
#[derive(Clone, Copy, PartialEq)]
pub enum PathDo { Open, Folder, Copy }
/// The right-click menu of a path (or web address) in the chat or terminal.
pub fn path_menu(m: PopupMenu, p: String, act: impl Fn(PathDo, String, &mut App) + Clone + 'static) -> PopupMenu {
    let item = |l: &str, d: PathDo| { let (p, act) = (p.clone(), act.clone()); PopupMenuItem::new(l.to_string()).on_click(move |_, _, cx| act(d, p.clone(), cx)) };
    if p.starts_with("http") { return m.item(item("Open link", PathDo::Open)).item(item("Copy link", PathDo::Copy)); }
    m.item(item("Open", PathDo::Open)).item(item("Show in folder", PathDo::Folder)).item(item("Copy path", PathDo::Copy))
}
/// An edit Claude wants to make and is waiting on.
struct Proposal { id: String, path: String, name: String, view: Option<Entity<DiffState>> }
struct Sound { player: rodio::Player, long: Option<Duration>, _out: rodio::MixerDeviceSink }

fn is_sound(p: &str) -> bool { matches!(p.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac") }
fn is_video(p: &str) -> bool { matches!(p.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v") }
fn load_sound(p: &str) -> Result<Sound, String> {
    use rodio::Source;
    let src = rodio::Decoder::try_from(std::fs::File::open(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut out = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string())?;
    out.log_on_drop(false);
    let player = rodio::Player::connect_new(out.mixer());
    player.pause();
    let long = src.total_duration();
    player.append(src);
    Ok(Sound { player, long, _out: out })
}
fn clock(d: Duration) -> String { format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60) }

pub enum FilesEvent { Say(String), Ask(String), Folder(String) }
impl EventEmitter<FilesEvent> for Files {}

#[derive(Clone, PartialEq, Debug)]
struct Change { low: String, at: i64, path: String, rel: String, kind: String, undo: bool, added: Option<u64>, removed: Option<u64> }
enum Body { Loading, Text(Entity<EditorState>), Diff(Entity<DiffState>), Image(PathBuf), Office(Vec<Block>), Sound(Sound), Note(String) }
struct Doc { path: String, body: Body, saved: String, diff: bool }
/// Naming a new file or folder, or renaming one.
struct Naming { at: Spot, kind: &'static str, input: Entity<InputState>, _sub: Subscription }

/// A file or folder of the list, being dragged.
#[derive(Clone)]
struct Dragged { at: Spot, name: String, dir: bool }
impl Dragged {
    /// Dropping it there would change something and can work.
    fn fits(&self, into: &Spot) -> bool {
        let (a, b) = (low(&full(&self.at)), low(&full(into)));
        low(&full(&(self.at.0.clone(), folder_of(&self.at.1).into()))) != b && !(self.dir && (a == b || b.starts_with(&format!("{a}/"))))
    }
}
impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(10.)).h(px(28.)).flex().items_center().gap(px(8.)).rounded(px(4.)).bg(theme::plate3()).border_1().border_color(theme::line2()).font_family(theme::body()).text_size(px(15.)).text_color(theme::t1())
            .child(Files::icon(if self.dir { "folder" } else { "file" }, theme::t3())).child(self.name.clone())
    }
}
/// A place in the list: one of its folders, and the path inside it ("" is that folder itself).
type Spot = (String, String);
fn full(s: &Spot) -> String { Path::new(&s.0).join(&s.1).to_string_lossy().replace('/', std::path::MAIN_SEPARATOR_STR) }
/// A path written one way, to compare.
fn low(p: &str) -> String { p.replace('\\', "/").trim_end_matches('/').to_lowercase() }
fn folder_of(rel: &str) -> &str { rel.rsplit_once('/').map_or("", |(d, _)| d) }
/// Where `p` is after `from` became `to`, if that touches it.
fn moved_path(p: &str, from: &str, to: &str) -> Option<String> {
    let n = |s: &str| s.replace('\\', "/").to_lowercase();
    if n(p) == n(from) { return Some(to.into()); }
    n(p).starts_with(&format!("{}/", n(from))).then(|| format!("{to}{}", &p[from.len()..]))
}

pub struct Files {
    sid: String,
    root: String,
    /// the folder the session works in; `root` can be another one you opened
    home: String,
    /// the path in the search box, once it is known to exist: is it a folder?
    typed: Option<(String, Option<u32>, bool)>,
    pub changes: Vec<Change>,
    /// other folders you added below, each on its own
    extra: Vec<String>,
    /// folders of the list that are closed
    shut: HashSet<String>,
    tree: HashMap<Spot, Vec<Value>>,
    expanded: HashSet<Spot>,
    only_changed: bool,
    q: Entity<InputState>,
    found: Option<(Vec<Spot>, Vec<Value>)>,
    asked: u32,
    tabs: Vec<String>,
    doc: Option<Doc>,
    naming: Option<Naming>,
    armed: Option<(String, Instant)>,
    refreshing: bool,
    asks: Vec<Proposal>,
    _subs: Vec<Subscription>,
}

fn name_of(p: &str) -> &str { p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(p) }
fn same(a: &str, b: &str) -> bool { low(a) == low(b) }
fn changes_of(v: &Value) -> Vec<Change> {
    v["files"].as_array().into_iter().flatten().map(|f| {
        let g = |k: &str| f[k].as_str().unwrap_or("").to_string();
        Change { low: low(&g("path")), at: f["at"].as_i64().unwrap_or(0), path: g("path"), rel: g("rel"), kind: g("kind"), undo: f["canUndo"].as_bool() == Some(true), added: f["added"].as_u64(), removed: f["removed"].as_u64() }
    }).collect()
}
/// Old and new text as the patch the diff view reads.
fn patch(name: &str, old: &str, new: &str) -> String {
    let (old, new) = (old.replace("\r\n", "\n"), new.replace("\r\n", "\n"));
    let d = similar::TextDiff::configure().timeout(Duration::from_millis(500)).diff_lines(old.as_str(), new.as_str());
    let mut u = d.unified_diff();
    u.context_radius(4).header(&format!("a/{name}"), &format!("b/{name}")).to_string()
}
/// The question about a selection, ready for the message box.
fn about(rel: &str, first: usize, last: usize, text: &str) -> String {
    let at = if first == last { format!("line {first}") } else { format!("lines {first}–{last}") };
    format!("In `{rel}` ({at}):\n```{}\n{}\n```\n", Path::new(rel).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default(), text.trim_end_matches('\n'))
}
fn language(p: &str) -> String {
    let e = Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match e.as_str() { "rs" => "rust", "js" | "mjs" | "cjs" | "jsx" => "javascript", "ts" | "tsx" => "typescript", "py" => "python", "md" => "markdown", "yml" => "yaml", "sh" => "bash", "cs" => "csharp", "htm" => "html", "" => "text", x => x }.into()
}

impl Files {
    pub fn new(sid: String, root: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let q = cx.new(|cx| InputState::new(window, cx).placeholder("Search files and text"));
        let subs = vec![cx.subscribe(&q, |t, _, e: &InputEvent, cx| if matches!(e, InputEvent::Change) { t.search(cx); }),
            cx.subscribe_in(&q, window, |t, _, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. }) { t.enter(window, cx); })];
        let saved = ask(cx, "get-setting", vec![json!("codeFolders")]);
        cx.spawn(async move |_, _| { let v = saved.await; let mut r = RECENT.write().unwrap(); if r.is_empty() { *r = v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).take(RECENTS).collect(); } }).detach();
        let (added, id) = (ask(cx, "get-setting", vec![json!("codeExtra")]), sid.clone());
        cx.spawn(async move |this, cx| { let v = added.await; let _ = this.update(cx, |t, cx| { if t.extra.is_empty() { t.extra = v[&id].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect(); } cx.notify(); }); }).detach();
        Self { extra: vec![], shut: HashSet::new(), sid, home: root.clone(), root, typed: None, changes: vec![], tree: HashMap::new(), expanded: HashSet::new(), only_changed: false, q, found: None, asked: 0, tabs: vec![], doc: None, naming: None, armed: None, refreshing: false, asks: vec![], _subs: subs }
    }
    fn say(&self, t: impl Into<String>, cx: &mut Context<Self>) { cx.emit(FilesEvent::Say(t.into())); }
    fn rel(&self, p: &str) -> String {
        let n = p.replace('\\', "/");
        for r in self.roots() {
            let r = r.trim_end_matches(['/', '\\']);
            if n.get(r.len() + 1..).is_some() && low(&n).starts_with(&format!("{}/", low(r))) { return n[r.len() + 1..].to_string(); }
        }
        p.to_string()
    }
    /// Every folder of the list, the main one first.
    fn roots(&self) -> Vec<String> { std::iter::once(self.root.clone()).chain(self.extra.iter().cloned()).collect() }
    /// Adds a folder below the others. The session may use it too.
    fn add(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.roots().iter().any(|r| same(r, &dir)) { return self.say("That folder is already in the list", cx); }
        self.extra.push(dir.clone());
        self.keep(None, cx);
        self.only_changed = false;
        self.refreshing = false;
        self.refresh(window, cx);
        cx.emit(FilesEvent::Folder(dir));
        cx.notify();
    }
    fn take_out(&mut self, dir: &str, cx: &mut Context<Self>) {
        self.extra.retain(|r| r != dir);
        self.shut.remove(dir);
        self.tree.retain(|k, _| k.0 != dir);
        self.expanded.retain(|k| k.0 != dir);
        self.keep(None, cx);
        cx.notify();
    }
    /// Remembers the added folders of this session.
    fn keep(&self, old: Option<String>, cx: &mut Context<Self>) {
        let (sid, dirs, now) = (self.sid.clone(), self.extra.clone(), ask(cx, "get-setting", vec![json!("codeExtra")]));
        cx.spawn(async move |_, cx| {
            let mut m = match now.await { Value::Object(m) => m, _ => Default::default() };
            if let Some(o) = old { m.remove(&o); }
            if dirs.is_empty() { m.remove(&sid); } else { m.insert(sid, json!(dirs)); }
            let _ = cx.update(|cx| ask(cx, "set-setting", vec![json!("codeExtra"), Value::Object(m)]).detach());
        }).detach();
    }

    // ---------------------------------------------------------------- data
    /// Called every two seconds while the view is on screen.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.refreshing { return; }
        self.refreshing = true;
        let changes = ask(cx, "rl-session-changes", vec![json!(self.sid)]);
        let mut dirs: Vec<Spot> = self.roots().into_iter().map(|r| (r, String::new())).collect();
        dirs.extend(self.expanded.iter().cloned());
        dirs.retain(|d| !self.shut.contains(&d.0));
        let lists: Vec<_> = dirs.into_iter().map(|d| { let job = ask(cx, "list-project-directory", vec![json!(d.0), json!(d.1)]); (d, job) }).collect();
        let open = self.doc.as_ref().map(|d| (d.path.clone(), ask(cx, "read-file-for-panel", vec![json!(d.path)])));
        cx.spawn_in(window, async move |this, cx| {
            let c = changes.await;
            let mut got = vec![];
            for (d, job) in lists { got.push((d, job.await)); }
            let disk = match open { Some((p, job)) => Some((p, job.await)), None => None };
            let _ = this.update_in(cx, |t, window, cx| {
                t.refreshing = false;
                let new = changes_of(&c);
                let moved = new != t.changes;
                t.changes = new;
                if t.changes.is_empty() { t.only_changed = false; }
                // another folder was opened meanwhile: these lists are the old one's
                let roots = t.roots();
                for (d, r) in got.into_iter().filter(|(d, _)| roots.contains(&d.0)) {
                    if let Some(l) = r["entries"].as_array() { t.tree.insert(d, l.clone()); } else if d.1.is_empty() { t.tree.insert(d, vec![]); } else { t.expanded.remove(&d); t.tree.remove(&d); }
                }
                // the open file changed on disk: show it, unless you are in the middle of an edit
                if let Some((p, v)) = disk {
                    let stale = !t.dirty(cx) && t.doc.as_ref().is_some_and(|d| d.path == p && !matches!(d.body, Body::Loading) && (v["content"].as_str().is_some_and(|c| c != d.saved) || moved && d.diff));
                    if stale { let diff = t.doc.as_ref().is_some_and(|d| d.diff); t.open(p, Some(diff), None, window, cx); }
                }
                cx.notify();
            });
        }).detach();
    }
    fn search(&mut self, cx: &mut Context<Self>) {
        let q = self.q.read(cx).value().trim().to_string();
        self.asked += 1;
        let n = self.asked;
        self.typed = None;
        if q.is_empty() { self.found = None; return cx.notify(); }
        if let Some((p, line)) = typed_path(&q) {
            self.found = Some((vec![], vec![]));
            let p2 = p.clone();
            let look = cx.background_spawn(async move { std::fs::metadata(&p2).ok().map(|m| m.is_dir()) });
            cx.spawn(async move |this, cx| {
                let is = look.await;
                let _ = this.update(cx, |t, cx| if t.asked == n { t.typed = is.map(|dir| (p, line, dir)); cx.notify(); });
            }).detach();
            return cx.notify();
        }
        let roots = self.roots();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let Ok(Some(jobs)) = this.update(cx, |t, cx| (t.asked == n).then(|| roots.into_iter().map(|r| (ask(cx, "rl-find-files", vec![json!(r), json!(q)]), ask(cx, "rl-grep", vec![json!(r), json!(q), Value::Null]), r)).collect::<Vec<_>>())) else { return };
            let l = |v: Value| v["files"].as_array().cloned().unwrap_or_default();
            let (mut names, mut text): (Vec<Spot>, Vec<Value>) = Default::default();
            for (i, (a, b, r)) in jobs.into_iter().enumerate() {
                names.extend(l(a.await).iter().filter_map(|x| x.as_str()).take(40).map(|x| (r.clone(), x.to_string())));
                for mut f in l(b.await) {
                    if i > 0 { f["rel"] = json!(format!("{}/{}", name_of(&r), f["rel"].as_str().unwrap_or(""))); }
                    text.push(f);
                }
            }
            let _ = this.update(cx, |t, cx| if t.asked == n {
                t.found = Some((names, text));
                cx.notify();
            });
        }).detach();
    }
    /// Enter in the search box: the path you typed, or the first thing found.
    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((p, line, dir)) = self.typed.clone() { return if dir { self.go(p, window, cx) } else { self.pick(p, None, line, window, cx) }; }
        let Some((names, text)) = &self.found else { return };
        if let Some(r) = names.first() { let p = full(r); return self.pick(p, None, None, window, cx); }
        if let Some(p) = text.first().and_then(|f| f["path"].as_str()).map(String::from) { let l = text[0]["matches"][0]["line"].as_u64().map(|l| l as u32); self.pick(p, None, l, window, cx); }
    }
    /// Shows another folder in the list. Open files stay open, and the session keeps working where it was.
    fn go(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        self.q.update(cx, |q, cx| q.set_value("", window, cx));
        self.asked += 1;
        (self.typed, self.found, self.naming, self.only_changed, self.refreshing) = (None, None, None, false, false);
        if !same(&self.root, &dir) {
            if !same(&dir, &self.home) {
                let mut r = RECENT.write().unwrap();
                r.retain(|x| !same(x, &dir));
                r.insert(0, dir.clone());
                r.truncate(RECENTS);
                ask(cx, "set-setting", vec![json!("codeFolders"), json!(*r)]).detach();
            }
            let old = std::mem::replace(&mut self.root, dir.clone());
            self.tree.retain(|k, _| k.0 != old);
            self.expanded.retain(|k| k.0 != old);
            self.shut.remove(&dir);
            if self.extra.iter().any(|r| same(r, &dir)) { self.extra.retain(|r| !same(r, &dir)); self.keep(None, cx); }
        }
        self.refresh(window, cx);
        cx.notify();
    }
    fn choose(&mut self, dir: bool, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        let job = ask(cx, if dir { "browse-folder" } else { "cl-pick-files" }, vec![]);
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let _ = this.update_in(cx, |t, window, cx| if dir { if let Some(p) = r.as_str() { if add { t.add(p.to_string(), window, cx) } else { t.go(p.to_string(), window, cx) } } } else {
                for p in r.as_array().into_iter().flatten().filter_map(|x| x.as_str()) { t.pick(p.to_string(), None, None, window, cx); }
            });
        }).detach();
    }
    /// The menu under the folder's name.
    fn places(&self, me: Entity<Self>) -> PopupMenu {
        let to = |label: String, dir: String| { let me = me.clone(); PopupMenuItem::new(label).icon("folder").on_click(move |_, window, cx| me.update(cx, |t, cx| t.go(dir.clone(), window, cx))) };
        let (a, b, c) = (me.clone(), me.clone(), me.clone());
        let mut m = PopupMenu::default()
            .item(PopupMenuItem::new("Open folder…").on_click(move |_, window, cx| a.update(cx, |t, cx| t.choose(true, false, window, cx))))
            .item(PopupMenuItem::new("Add folder below…").on_click(move |_, window, cx| c.update(cx, |t, cx| t.choose(true, true, window, cx))))
            .item(PopupMenuItem::new("Open file…").on_click(move |_, window, cx| b.update(cx, |t, cx| t.choose(false, false, window, cx))));
        if !same(&self.root, &self.home) { m = m.separator().item(to("Session folder".into(), self.home.clone()).icon("back")); }
        m = m.separator();
        for r in RECENT.read().unwrap().iter().filter(|r| !same(r, &self.root) && !same(r, &self.home)) { m = m.item(to(name_of(r).to_string(), r.clone())); }
        let root = self.root.clone();
        m.separator().item(PopupMenuItem::new("Copy path").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(root.clone()))))
    }
    fn dirty(&self, cx: &App) -> bool { matches!(&self.doc, Some(Doc { body: Body::Text(e), saved, .. }) if *e.read(cx).value() != **saved) }
    fn sure(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.armed.take().is_some_and(|(k, at)| k == key && at.elapsed() < Duration::from_secs(4)) { return true; }
        self.armed = Some((key.into(), Instant::now()));
        cx.notify();
        false
    }
    fn armed(&self, key: &str) -> bool { self.armed.as_ref().is_some_and(|a| a.0 == key && a.1.elapsed() < Duration::from_secs(4)) }
    fn leave(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dirty(cx) || self.sure("leave", cx) { return true; }
        self.say("Not saved yet. Press again to drop your edits", cx);
        false
    }
    /// Shows a file; `diff` picks its changes or its text, by default the changes when there are some.
    pub fn open(&mut self, path: String, diff: Option<bool>, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let change = self.changes.iter().find(|c| same(&c.path, &path)).cloned();
        let diff = change.as_ref().is_some_and(|c| c.undo) && diff.unwrap_or(line.is_none());
        if !self.tabs.iter().any(|t| same(t, &path)) { self.tabs.push(path.clone()); }
        let keep = self.doc.as_ref().is_some_and(|d| d.path == path && d.diff == diff);
        if !keep { self.doc = Some(Doc { path: path.clone(), body: Body::Loading, saved: String::new(), diff }); }
        let gone = change.as_ref().is_some_and(|c| c.kind == "deleted");
        let now = ask(cx, "read-file-for-panel", vec![json!(path)]);
        let old = diff.then(|| ask(cx, "rl-change-original", vec![json!(self.sid), json!(path)]));
        cx.spawn_in(window, async move |this, cx| {
            let now = now.await;
            let old = match old { Some(j) => Some(j.await), None => None };
            let _ = this.update_in(cx, |t, window, cx| {
                if !t.doc.as_ref().is_some_and(|d| d.path == path && d.diff == diff) || keep && t.dirty(cx) { return; }
                let text = now["content"].as_str().map(String::from);
                let body = if let Some(o) = old.as_ref().and_then(|o| o["text"].as_str()).filter(|_| text.is_some() || gone) {
                    let name = name_of(&path).to_string();
                    match DiffFile::parse(&patch(&name, o, text.as_deref().unwrap_or(""))) {
                        Ok(files) if !files.is_empty() => Body::Diff(cx.new(|cx| DiffState::new(files, cx))),
                        _ => Body::Note("This file is back to how it was.".into()),
                    }
                } else if super::chat::is_image(&path) && Path::new(&path).is_file() { Body::Image(path.clone().into()) }
                else if office::is_office(&path) {
                    let ext = path.rsplit('.').next().unwrap_or("").to_lowercase().replace("xlsm", "xlsx");
                    match std::fs::File::open(&path).map_err(|e| e.to_string()).and_then(|f| office::read(std::io::BufReader::new(f), &ext)) { Ok(b) => Body::Office(b), Err(e) => Body::Note(format!("Relay can't read this file. {e}")) }
                } else if is_sound(&path) { match load_sound(&path) { Ok(s) => Body::Sound(s), Err(e) => Body::Note(format!("Relay can't play this. {e}")) } }
                else if is_video(&path) { Body::Note("Videos play in your video app.".into()) }
                else if let Some(c) = &text {
                    let st = cx.new(|cx| EditorState::new(window, cx).language(language(&path)).line_number(true).soft_wrap(false).default_value(c.clone()));
                    cx.observe(&st, |_, _, cx| cx.notify()).detach();
                    if let Some(l) = line { st.update(cx, |s, cx| { s.set_cursor_position(Position::new(l.saturating_sub(1), 0), window, cx); s.focus(window, cx); }); }
                    Body::Text(st)
                } else { Body::Note(now["error"].as_str().unwrap_or("Relay can't show this kind of file.").into()) };
                t.doc = Some(Doc { path, body, saved: text.unwrap_or_default(), diff });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn pick(&mut self, path: String, diff: Option<bool>, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) {
        if self.doc.as_ref().is_some_and(|d| same(&d.path, &path)) && diff.is_none() {
            if let (Some(Doc { body: Body::Text(e), .. }), Some(l)) = (&self.doc, line) { return e.clone().update(cx, |s, cx| { s.set_cursor_position(Position::new(l.saturating_sub(1), 0), window, cx); s.focus(window, cx); }); }
            if line.is_none() { return; }
        }
        if self.leave(cx) { self.open(path, diff, line, window, cx); }
    }
    pub fn empty(&self) -> bool { self.tree.is_empty() }
    /// The session got its real id from Claude.
    pub fn rekey(&mut self, sid: String, cx: &mut Context<Self>) { let old = std::mem::replace(&mut self.sid, sid); if !self.extra.is_empty() { self.keep(Some(old), cx); } }
    pub fn show(&mut self, path: String, line: Option<u32>, window: &mut Window, cx: &mut Context<Self>) { self.pick(path, None, line, window, cx); }
    /// Claude asks before it changes a file (Settings > Review edits).
    pub fn propose(&mut self, id: String, d: &Value, cx: &mut Context<Self>) {
        let path = d["oldFilePath"].as_str().unwrap_or("").to_string();
        let name = name_of(&path).to_string();
        let view = DiffFile::parse(&patch(&name, d["oldContent"].as_str().unwrap_or(""), d["newContent"].as_str().unwrap_or(""))).ok().filter(|f| !f.is_empty()).map(|f| cx.new(|cx| DiffState::new(f, cx)));
        self.asks.push(Proposal { id, path, name, view });
        cx.notify();
    }
    /// Claude closed it itself (one, or all).
    pub fn withdraw(&mut self, id: Option<&str>, cx: &mut Context<Self>) { self.asks.retain(|a| id.is_some_and(|i| a.id != i)); cx.notify(); }
    fn answer(&mut self, yes: bool, cx: &mut Context<Self>) {
        if self.asks.is_empty() { return; }
        let a = self.asks.remove(0);
        super::backend::send("mcp-diff-response", vec![json!(self.sid), json!(a.id), json!(if yes { "accept" } else { "reject" }), Value::Null]);
        cx.notify();
    }
    fn play(&mut self, cx: &mut Context<Self>) {
        let Some(Doc { path, body: Body::Sound(s), .. }) = &mut self.doc else { return };
        if s.player.empty() { match load_sound(path) { Ok(n) => *s = n, Err(e) => { let e = format!("Could not play it. {e}"); return self.say(e, cx); } } }
        if s.player.is_paused() { s.player.play(); } else { s.player.pause(); return cx.notify(); }
        // the clock moves while it plays
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let on = this.update(cx, |t, cx| { cx.notify(); matches!(&t.doc, Some(Doc { body: Body::Sound(s), .. }) if !s.player.is_paused() && !s.player.empty()) });
            if on.unwrap_or(false) != true { break; }
        }).detach();
        cx.notify();
    }
    fn close_tab(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.doc.as_ref().is_some_and(|d| same(&d.path, path));
        if shown && !self.leave(cx) { return; }
        self.tabs.retain(|t| !same(t, path));
        if shown { self.doc = None; if let Some(n) = self.tabs.last().cloned() { self.open(n, None, None, window, cx); } }
        cx.notify();
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(Doc { path, body: Body::Text(e), saved, .. }) = &self.doc else { return };
        let text = e.read(cx).value().to_string();
        if text == *saved { return; }
        let (path, job) = (path.clone(), ask(cx, "save-file-for-panel", vec![json!(path), json!(text)]));
        cx.spawn(async move |this, cx| {
            let r = job.await;
            let _ = this.update(cx, |t, cx| {
                if r["ok"].as_bool() != Some(true) { return t.say(format!("Could not save. {}", r["error"].as_str().unwrap_or("")), cx); }
                if let Some(d) = t.doc.as_mut().filter(|d| d.path == path) { d.saved = text; }
                t.say(format!("Saved {}", name_of(&path)), cx);
                cx.notify();
            });
        }).detach();
    }
    fn undo(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let job = ask(cx, "rl-change-undo", vec![json!(self.sid), json!(path)]);
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let _ = this.update_in(cx, |t, window, cx| {
                if r["ok"].as_bool() != Some(true) { return t.say(format!("Could not undo. {}", r["error"].as_str().unwrap_or("")), cx); }
                let gone = r["trashed"].as_bool() == Some(true);
                t.say(if gone { format!("{} moved to the Recycle Bin", name_of(&path)) } else { format!("{} is back to how it was", name_of(&path)) }, cx);
                t.changes.retain(|c| !same(&c.path, &path));
                if gone { t.close_tab(&path, window, cx); } else { t.open(path, Some(false), None, window, cx); }
            });
        }).detach();
    }
    /// Puts the selected lines, with their place, into the message box.
    fn ask_about(&mut self, cx: &mut Context<Self>) {
        let Some(Doc { path, body: Body::Text(e), .. }) = &self.doc else { return };
        let st = e.read(cx);
        let (r, all) = (st.selected_range(), st.value().to_string());
        let Some(text) = all.get(r.clone()).filter(|t| !t.trim().is_empty()) else { return self.say("Select some lines first", cx) };
        let line = |at: usize| all[..at].matches('\n').count() + 1;
        let q = about(&self.rel(path), line(r.start), line(r.start + text.trim_end_matches('\n').len()), text);
        cx.emit(FilesEvent::Ask(q));
    }

    // ---------------------------------------------------------------- files and folders
    fn name_it(&mut self, at: Spot, kind: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.only_changed = false;
        let now = if kind == "rename" { name_of(&at.1).to_string() } else { String::new() };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(if kind == "directory" { "Folder name" } else { "File name" }).default_value(now));
        input.update(cx, |i, cx| i.focus(window, cx));
        if kind != "rename" { self.shut.remove(&at.0); if !at.1.is_empty() { self.expanded.insert(at.clone()); } }
        let sub = cx.subscribe_in(&input, window, |t, i, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => { let v = i.read(cx).value().trim().to_string(); t.named(v, window, cx); }
            InputEvent::Blur => { t.naming = None; cx.notify(); }
            _ => {}
        });
        self.naming = Some(Naming { at, kind, input, _sub: sub });
        cx.notify();
    }
    fn named(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.naming.take() else { return };
        if name.is_empty() { return cx.notify(); }
        let job = if n.kind == "rename" { ask(cx, "manage-project-entry", vec![json!(n.at.0), json!(n.at.1), json!("rename"), json!(name)]) } else { ask(cx, "rl-new-entry", vec![json!(n.at.0), json!(n.at.1), json!(name), json!(n.kind)]) };
        self.after(job, n.kind == "file", window, cx);
    }
    fn after(&mut self, job: Task<Value>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let _ = this.update_in(cx, |t, window, cx| {
                if r.is_null() || r["error"].is_string() || r["ok"].as_bool() == Some(false) { t.say(r["error"].as_str().unwrap_or("That did not work").to_string(), cx); }
                else if let Some(p) = r["path"].as_str().filter(|_| open) { t.pick(p.to_string(), None, None, window, cx); }
                t.refresh(window, cx);
                cx.notify();
            });
        }).detach();
    }

    // ---------------------------------------------------------------- drawing
    fn icon(name: &str, c: Hsla) -> Svg { svg().path(SharedString::from(format!("ui/{name}.svg"))).size(px(14.)).flex_none().text_color(c) }
    fn button(id: &'static str, label: &str) -> Stateful<Div> { div().id(id).flex_none().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_size(px(15.)).font_weight(FontWeight::MEDIUM).bg(theme::plate2()).text_color(theme::t2()).hover(|s| s.bg(theme::plate3()).text_color(theme::t1())).child(label.to_string()) }
    fn drop_in(&mut self, d: &Dragged, into: Spot, window: &mut Window, cx: &mut Context<Self>) {
        if !d.fits(&into) { return; }
        let job = ask(cx, "rl-move-entry", vec![json!(d.at.0), json!(d.at.1), json!(into.1), json!(into.0)]);
        cx.spawn_in(window, async move |this, cx| {
            let r = job.await;
            let _ = this.update_in(cx, |t, window, cx| {
                if let (Some(a), Some(b)) = (r["from"].as_str(), r["to"].as_str()) {
                    // what is open stays open, at its new place
                    for p in t.tabs.iter_mut() { if let Some(n) = moved_path(p, a, b) { *p = n; } }
                    if let Some(d) = &mut t.doc { if let Some(n) = moved_path(&d.path, a, b) { d.path = n; } }
                    if !into.1.is_empty() { t.expanded.insert(into); }
                } else { t.say(r["error"].as_str().unwrap_or("That did not work").to_string(), cx); }
                t.refreshing = false;
                t.refresh(window, cx);
                cx.notify();
            });
        }).detach();
    }
    /// Dropped from outside: a folder is added below, files open in tabs.
    fn dropped(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        for p in paths { let s = p.to_string_lossy().into_owned(); if p.is_dir() { self.add(s, window, cx); } else { self.pick(s, None, None, window, cx); } }
    }
    fn line(id: String, depth: usize, on: bool) -> Stateful<Div> { div().id(SharedString::from(id)).h(px(28.)).pl(px(10. + depth as f32 * 14.)).pr(px(8.)).flex().items_center().gap(px(8.)).rounded(px(4.)).cursor_pointer().text_size(px(15.)).when(on, |d| d.bg(theme::plate3()).text_color(theme::t1())).hover(|s| s.bg(theme::plate2())) }
    fn delta(c: &Change) -> Div {
        let d = div().flex_none().flex().gap(px(6.)).text_size(px(14.));
        match c.kind.as_str() {
            "deleted" => d.child(div().text_color(theme::danger()).child("deleted")),
            k => d.children((k == "new").then(|| div().text_color(theme::accent()).child("new"))).children(c.added.map(|n| div().text_color(theme::accent()).child(format!("+{n}")))).children(c.removed.filter(|n| *n > 0).map(|n| div().text_color(theme::danger()).child(format!("−{n}")))),
        }
    }
    fn branch(&self, at: &Spot, depth: usize, out: &mut Vec<AnyElement>, cx: &Context<Self>) {
        if let Some(n) = self.naming.as_ref().filter(|n| n.kind != "rename" && n.at == *at) { out.push(div().h(px(30.)).pl(px(depth as f32 * 14.)).child(Input::new(&n.input).appearance(false).bordered(false)).into_any_element()); }
        for e in self.tree.get(at).into_iter().flatten().take(2000) {
            let (r, name, dir) = ((at.0.clone(), e["relativePath"].as_str().unwrap_or("").replace('\\', "/")), e["name"].as_str().unwrap_or("").to_string(), e["type"] == "directory");
            if let Some(n) = self.naming.as_ref().filter(|n| n.kind == "rename" && n.at == r) { out.push(div().h(px(30.)).pl(px(depth as f32 * 14.)).child(Input::new(&n.input).appearance(false).bordered(false)).into_any_element()); continue; }
            let full = full(&r);
            let mine = low(&full);
            let open = self.expanded.contains(&r);
            let change = self.changes.iter().any(|c| c.low.strip_prefix(&mine).is_some_and(|x| if dir { x.starts_with('/') } else { x.is_empty() }));
            let (r1, r2, f1, me) = (r.clone(), r.clone(), full.clone(), cx.entity());
            out.push(Self::line(format!("t {mine}"), depth, self.doc.as_ref().is_some_and(|d| same(&d.path, &full)))
                .child(if dir { Self::icon("chev", theme::t4()).when(!open, |s| s.with_transformation(Transformation::rotate(percentage(0.75)))) } else { Self::icon("file", theme::t4()) })
                .child(div().flex_1().min_w_0().truncate().child(name)).children(change.then(|| div().size(px(6.)).rounded(px(3.)).bg(theme::accent())))
                .on_click(cx.listener(move |t, _, window, cx| if dir { if !t.expanded.remove(&r1) { t.expanded.insert(r1.clone()); t.refreshing = false; t.refresh(window, cx); } cx.notify(); } else { t.pick(f1.clone(), None, None, window, cx) }))
                .on_drag(Dragged { at: r.clone(), name: e["name"].as_str().unwrap_or("").into(), dir }, |d, _, _, cx| cx.new(|_| d.clone()))
                // onto a folder: into it; onto a file: beside it
                .map(|d| {
                    let into = if dir { r.clone() } else { (r.0.clone(), folder_of(&r.1).to_string()) };
                    let at = into.clone();
                    d.drag_over::<Dragged>(move |s, d, _, _| if d.fits(&at) { s.bg(theme::plate3()) } else { s }).on_drop(cx.listener(move |t, d: &Dragged, window, cx| t.drop_in(d, into.clone(), window, cx)))
                })
                .context_menu(move |m, _, _| {
                    type Do = fn(&mut Files, Spot, String, &mut Window, &mut Context<Files>);
                    let item = |l: &str, f: Do| { let (me, r, p) = (me.clone(), r2.clone(), full.clone()); PopupMenuItem::new(l.to_string()).on_click(move |_, window, cx| me.update(cx, |t, cx| f(t, r.clone(), p.clone(), window, cx))) };
                    let mut m = m;
                    if dir { m = m.item(item("Open folder", |t, _, p, w, cx| t.go(p, w, cx)).icon("folder")).separator().item(item("New file", |t, r, _, w, cx| t.name_it(r, "file", w, cx))).item(item("New folder", |t, r, _, w, cx| t.name_it(r, "directory", w, cx))).separator(); }
                    m.item(item("Rename", |t, r, _, w, cx| t.name_it(r, "rename", w, cx)))
                        .item(item("Copy path", |t, _, p, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(p)); t.say("Path copied", cx); }))
                        .item(item("Show in folder", |_, _, p, _, cx| ask(cx, "cl-reveal", vec![json!(p)]).detach()))
                        .separator().item(item("Move to Recycle Bin", |t, r, p, w, cx| {
                            if t.doc.as_ref().is_some_and(|d| same(&d.path, &p)) { if !t.leave(cx) { return; } t.doc = None; }
                            t.tabs.retain(|x| !same(x, &p));
                            let job = ask(cx, "rl-trash-entry", vec![json!(r.0), json!(r.1)]);
                            t.after(job, false, w, cx);
                        }).danger())
                }).into_any_element());
            if dir && open { self.branch(&r, depth + 1, out, cx); }
        }
    }
    /// The name above each folder, once there is more than one.
    fn section(&self, root: &str, extra: bool, cx: &Context<Self>) -> AnyElement {
        let (open, at, me) = (!self.shut.contains(root), (root.to_string(), String::new()), cx.entity());
        let (r1, r2, a1, a2) = (root.to_string(), root.to_string(), at.clone(), at.clone());
        let name = Some(name_of(root)).filter(|n| !n.is_empty()).unwrap_or(root).to_string();
        div().id(SharedString::from(format!("s {}", low(root)))).h(px(32.)).px(px(10.)).flex().items_center().gap(px(8.)).cursor_pointer().when(extra, |d| d.mt(px(10.)).border_t_1().border_color(theme::line()))
            .hover(|s| s.bg(theme::plate())).drag_over::<Dragged>(move |s, d, _, _| if d.fits(&a1) { s.bg(theme::plate3()) } else { s }).on_drop(cx.listener(move |t, d: &Dragged, window, cx| t.drop_in(d, a2.clone(), window, cx)))
            .child(Self::icon("chev", theme::t3()).when(!open, |s| s.with_transformation(Transformation::rotate(percentage(0.75)))))
            .child(div().flex_1().min_w_0().truncate().label(px(14.)).text_color(theme::t2()).child(theme::up(&name)))
            .children(extra.then(|| div().id("out").size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).hover(|s| s.bg(theme::plate3())).child(Self::icon("x", theme::t4()).size(px(10.)))
                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Remove from the list").build(window, cx)).on_click(cx.listener(move |t, _, _, cx| { cx.stop_propagation(); t.take_out(&r2, cx); }))))
            .on_click(cx.listener(move |t, _, window, cx| { if !t.shut.remove(&r1) { t.shut.insert(r1.clone()); } t.refreshing = false; t.refresh(window, cx); cx.notify(); }))
            .context_menu(move |m, _, _| {
                type Do = fn(&mut Files, Spot, &mut Window, &mut Context<Files>);
                let item = |l: &str, f: Do| { let (me, at) = (me.clone(), at.clone()); PopupMenuItem::new(l.to_string()).on_click(move |_, window, cx| me.update(cx, |t, cx| f(t, at.clone(), window, cx))) };
                let m = m.item(item("New file", |t, a, w, cx| t.name_it(a, "file", w, cx))).item(item("New folder", |t, a, w, cx| t.name_it(a, "directory", w, cx))).separator()
                    .item(item("Copy path", |t, a, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(a.0)); t.say("Path copied", cx); }))
                    .item(item("Show in folder", |_, a, _, cx| ask(cx, "cl-reveal", vec![json!(a.0)]).detach()));
                if extra { m.separator().item(item("Remove from the list", |t, a, _, cx| t.take_out(&a.0, cx))) } else { m }
            }).into_any_element()
    }
    fn results(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some((names, text)) = &self.found else { return vec![] };
        let head = |t: &str| div().px(px(10.)).pt(px(10.)).pb(px(4.)).label(px(14.)).text_color(theme::t4()).child(theme::up(t)).into_any_element();
        let mut v = vec![];
        if let Some((p, _, dir)) = &self.typed {
            v.push(Self::line("typed".into(), 0, true).child(Self::icon(if *dir { "folder" } else { "file" }, theme::accent())).child(div().flex_none().child(if *dir { "Open folder" } else { "Open file" })).child(div().flex_1().min_w_0().truncate().text_color(theme::t3()).child(name_of(p).to_string())).on_click(cx.listener(|t, _, window, cx| t.enter(window, cx))).into_any_element());
            return v;
        }
        if names.is_empty() && text.is_empty() { v.push(div().p(px(10.)).text_color(theme::t3()).child("Nothing found").into_any_element()); }
        if !names.is_empty() { v.push(head("Files")); }
        for s in names {
            let (p, r) = (full(s), &s.1);
            v.push(Self::line(format!("n {p}"), 0, false).child(Self::icon("file", theme::t4())).child(div().flex_none().max_w(relative(0.6)).truncate().text_color(theme::t1()).child(name_of(r).to_string())).child(div().flex_1().min_w_0().truncate().text_color(theme::t4()).child(r.clone())).on_click(cx.listener(move |t, _, window, cx| t.pick(p.clone(), None, None, window, cx))).into_any_element());
        }
        if !text.is_empty() { v.push(head("In files")); }
        for f in text.iter().take(80) {
            v.push(div().px(px(10.)).pt(px(6.)).text_size(px(15.)).truncate().text_color(theme::t1()).child(f["rel"].as_str().unwrap_or("").to_string()).into_any_element());
            for m in f["matches"].as_array().into_iter().flatten().take(20) {
                let (p, l) = (f["path"].as_str().unwrap_or("").to_string(), m["line"].as_u64().unwrap_or(1) as u32);
                let g = |k: &str| m[k].as_str().unwrap_or("").to_string();
                v.push(Self::line(format!("g {p} {l} {}", m["col"]), 0, false).font_family(theme::MONO).text_size(px(13.)).child(div().flex_none().w(px(36.)).text_color(theme::t4()).child(l.to_string())).child(div().flex_1().min_w_0().flex().overflow_hidden().whitespace_nowrap().child(g("pre").trim_start().to_string()).child(div().text_color(theme::accent()).child(g("hit"))).child(g("post")))
                    .on_click(cx.listener(move |t, _, window, cx| t.pick(p.clone(), None, Some(l), window, cx))).into_any_element());
            }
        }
        v
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.dirty(cx);
        let mut list = vec![];
        if self.found.is_some() { list = self.results(cx); }
        else if self.only_changed {
            for c in &self.changes {
                let p = c.path.clone();
                let when = chrono::DateTime::from_timestamp_millis(c.at).filter(|_| c.at > 0).map(|t| super::chat::clock(t.with_timezone(&chrono::Local).naive_local(), chrono::Local::now().date_naive()));
                let folder = folder_of(&c.rel.replace('\\', "/")).to_string();
                list.push(Self::line(format!("c {}", c.path), 0, self.doc.as_ref().is_some_and(|d| same(&d.path, &p))).h(px(46.)).child(div().flex_1().min_w_0().line_height(px(19.))
                    .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().truncate().text_color(theme::t1()).child(name_of(&c.path).to_string())).child(Self::delta(c)))
                    .child(div().flex().gap(px(6.)).text_size(px(13.)).text_color(theme::t4()).children(when.map(|w| div().flex_none().text_color(theme::t3()).child(w))).children((!folder.is_empty()).then(|| div().flex_1().min_w_0().truncate().child(format!("| {folder}")))))).on_click(cx.listener(move |t, _, window, cx| t.pick(p.clone(), None, None, window, cx))).into_any_element());
            }
        } else {
            let roots = self.roots();
            let many = roots.len() > 1;
            for (i, r) in roots.into_iter().enumerate() {
                if many { list.push(self.section(&r, i > 0, cx)); }
                if many && self.shut.contains(&r) { continue; }
                let (at, n) = ((r, String::new()), list.len());
                self.branch(&at, 0, &mut list, cx);
                if list.len() == n && self.tree.contains_key(&at) { list.push(div().p(px(10.)).text_color(theme::t3()).child("This folder is empty.").into_any_element()); }
            }
        }
        let seg = |id: &'static str, label: String, on: bool, v: bool, cx: &mut Context<Self>| div().id(id).flex_1().h(px(26.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().text_size(px(15.)).when(on, |d| d.bg(theme::plate3()).text_color(theme::t1())).when(!on, |d| d.text_color(theme::t3())).child(label).on_click(cx.listener(move |t, _, _, cx| { t.only_changed = v; cx.notify(); }));
        let small = |id: &'static str, icon: &'static str, tip: &'static str| div().id(id).flex_none().size(px(26.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(Self::icon(icon, theme::t2()).size(px(16.))).tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx));
        let (place, me): (Rc<Cell<Bounds<Pixels>>>, _) = (Default::default(), cx.entity());
        let at = place.clone();
        let folder = div().id("folder").relative().flex_1().min_w_0().h(px(26.)).px(px(6.)).flex().items_center().gap(px(7.)).rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(theme::t1())
            .child(canvas(move |b, _, _| place.set(b), |_, _, _, _| {}).absolute().inset_0())
            .child(Self::icon("folder", if same(&self.root, &self.home) { theme::t3() } else { theme::accent() })).child(div().min_w_0().truncate().child(name_of(&self.root).to_string())).child(Self::icon("chev", theme::t4()).size(px(11.)))
            .on_click(move |e, window, cx| { let m = me.read(cx).places(me.clone()); super::menu::open(m, e.position(), Some(at.get()), window, cx) });
        let bar = div().flex_none().h(px(38.)).px(px(8.)).flex().items_center().gap(px(2.)).border_b_1().border_color(theme::line()).child(folder)
            .child(small("nf", "newfile", "New file").on_click(cx.listener(|t, _, w, cx| { let at = (t.root.clone(), String::new()); t.name_it(at, "file", w, cx) })))
            .child(small("nd", "newfolder", "New folder").on_click(cx.listener(|t, _, w, cx| { let at = (t.root.clone(), String::new()); t.name_it(at, "directory", w, cx) })))
            .child(small("rf", "refresh", "Refresh").on_click(cx.listener(|t, _, w, cx| { t.refreshing = false; t.refresh(w, cx); })))
            .child(small("cl", "collapse", "Close all folders").on_click(cx.listener(|t, _, _, cx| { t.expanded.clear(); cx.notify(); })));
        let side = div().id("side").drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::plate())).flex_none().w(px(250.)).h_full().flex().flex_col().border_r_1().border_color(theme::line()).child(bar)
            .child(div().p(px(10.)).flex().flex_col().gap(px(8.))
                .child(div().h(px(34.)).px(px(4.)).flex().items_center().rounded(px(5.)).bg(theme::plate()).border_1().border_color(theme::line()).child(div().flex_1().min_w_0().child(Input::new(&self.q).appearance(false).bordered(false))))
                .children((!self.changes.is_empty()).then(|| div().flex().p(px(3.)).rounded(px(6.)).bg(theme::inset()).child(seg("all", "All files".into(), !self.only_changed, false, cx)).child(seg("claude", format!("Changed {}", self.changes.len()), self.only_changed, true, cx)))))
            .child(div().id("files").flex_1().min_h_0().overflow_y_scroll().px(px(6.)).pb(px(6.)).flex().flex_col()
                .child(div().flex_none().children(list))
                // the empty space below: a folder dropped here is shown on its own
                .children((self.found.is_none() && !self.only_changed).then(|| div().id("below").flex_grow(1.).flex_shrink_0().min_h(px(64.)).mt(px(6.)).rounded(px(4.))
                    .drag_over::<Dragged>(|s, d, _, _| if d.dir { s.bg(theme::plate2()) } else { s }).drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::plate2()))
                    .on_drop(cx.listener(|t, d: &Dragged, window, cx| if d.dir { t.add(full(&d.at), window, cx) } else if t.extra.is_empty() { let at = (t.root.clone(), String::new()); t.drop_in(d, at, window, cx) })))));
        let tabs = div().id("tabs").flex_none().h(px(38.)).flex().overflow_x_scroll().border_b_1().border_color(theme::line()).children(self.tabs.iter().enumerate().map(|(i, p)| {
            let on = self.doc.as_ref().is_some_and(|d| same(&d.path, p));
            let (a, b) = (p.clone(), p.clone());
            div().id(("tab", i)).flex_none().h_full().pl(px(14.)).pr(px(6.)).flex().items_center().gap(px(8.)).border_r_1().border_color(theme::line()).cursor_pointer().text_size(px(15.)).when(on, |d| d.bg(theme::plate()).text_color(theme::t1())).when(!on, |d| d.text_color(theme::t3())).child(name_of(p).to_string()).children((on && dirty).then(|| div().size(px(7.)).rounded(px(4.)).bg(theme::accent())))
                .on_click(cx.listener(move |t, _, window, cx| t.pick(a.clone(), None, None, window, cx)))
                .on_mouse_down(MouseButton::Middle, cx.listener({ let p = p.clone(); move |t, _, window, cx| t.close_tab(&p, window, cx) }))
                .child(div().id(("tab-x", i)).size(px(20.)).flex().items_center().justify_center().rounded(px(4.)).hover(|s| s.bg(theme::plate3())).child(Self::icon("x", theme::t4()).size(px(10.))).on_click(cx.listener(move |t, _, window, cx| { cx.stop_propagation(); t.close_tab(&b, window, cx) })))
        }));
        let main = if let Some(a) = self.asks.first() {
            let more = self.asks.len() - 1;
            div().flex_1().min_h_0().flex().flex_col()
                .child(div().flex_none().px(px(14.)).py(px(10.)).flex().items_center().gap(px(8.)).bg(theme::plate())
                    .child(div().flex_1().min_w_0().child(div().text_color(theme::t1()).truncate().child(format!("Claude wants to change {}", a.name))).child(div().text_size(px(14.)).text_color(theme::t4()).truncate().child(if more > 0 { format!("{} · {more} more after this", self.rel(&a.path)) } else { self.rel(&a.path) })))
                    .child(Self::button("no", "Reject").on_click(cx.listener(|t, _, _, cx| t.answer(false, cx))))
                    .child(Self::button("yes", "Accept").bg(theme::paper()).text_color(theme::ink()).on_click(cx.listener(|t, _, _, cx| t.answer(true, cx)))))
                .child(div().flex_1().min_h_0().child(match &a.view { Some(v) => Diff::new(v).line_number(true).header_visible(false).size_full().into_any_element(), None => div().p(px(20.)).text_color(theme::t3()).child("Nothing changes in this file.").into_any_element() })).into_any_element()
        } else { match &self.doc {
            None => div().flex_1().flex().flex_col().items_center().justify_center().gap(px(6.)).child(div().heading(px(28.)).text_color(theme::t1()).child(theme::up("Pick a file"))).child(div().text_color(theme::t3()).child("Files Claude changes are marked with a dot.")).into_any_element(),
            Some(d) => {
                let change = self.changes.iter().find(|c| same(&c.path, &d.path)).cloned();
                let (p1, p2, p3) = (d.path.clone(), d.path.clone(), d.path.clone());
                let bar = div().flex_none().h(px(44.)).px(px(12.)).flex().items_center().gap(px(8.))
                    .children(change.as_ref().filter(|c| c.undo && c.kind != "deleted").map(|_| div().flex().p(px(2.)).rounded(px(6.)).bg(theme::inset()).children([(true, "Changes"), (false, "File")].map(|(v, l)| { let p = p1.clone(); div().id(l).h(px(26.)).px(px(10.)).flex().items_center().rounded(px(4.)).cursor_pointer().text_size(px(15.)).when(d.diff == v, |x| x.bg(theme::plate3()).text_color(theme::t1())).when(d.diff != v, |x| x.text_color(theme::t3())).child(l).on_click(cx.listener(move |t, _, window, cx| if t.leave(cx) { t.open(p.clone(), Some(v), None, window, cx) })) }))))
                    .children(change.as_ref().map(Self::delta)).child(div().flex_1().min_w_0().truncate().text_size(px(14.)).text_color(theme::t4()).child(self.rel(&d.path)))
                    .children(matches!(&d.body, Body::Text(e) if !e.read(cx).selected_range().is_empty()).then(|| Self::button("ask", "Ask").on_click(cx.listener(|t, _, _, cx| t.ask_about(cx)))))
                    .children(change.filter(|c| c.undo).map(|c| { let key = format!("undo {}", c.path); Self::button("undo", match (self.armed(&key), c.kind == "new") { (true, true) => "Remove file?", (true, false) => "Undo all?", (_, true) => "Remove file", _ => "Undo all" }).on_click(cx.listener(move |t, _, window, cx| if t.sure(&key, cx) { t.undo(p2.clone(), window, cx) })) }))
                    .children(dirty.then(|| Self::button("save", "Save").bg(theme::paper()).text_color(theme::ink()).on_click(cx.listener(|t, _, _, cx| t.save(cx)))));
                let body = match &d.body {
                    Body::Loading => div().into_any_element(),
                    Body::Text(e) => Editor::new(e).appearance(false).bordered(false).h(relative(1.)).into_any_element(),
                    Body::Diff(s) => Diff::new(s).line_number(true).header_visible(false).size_full().into_any_element(),
                    Body::Image(p) => div().size_full().p(px(20.)).flex().items_center().justify_center().child(img(p.clone()).max_w_full().max_h_full().object_fit(ObjectFit::Contain)).into_any_element(),
                    Body::Office(b) => {
                        let mut v: Vec<AnyElement> = vec![];
                        for b in b { v.push(match b {
                            Block::Head(t) => div().pt(px(14.)).pb(px(4.)).text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::t1()).child(t.clone()).into_any_element(),
                            Block::Para(t) => div().py(px(4.)).child(t.clone()).into_any_element(),
                            Block::Row(c) => div().flex().border_b_1().border_color(theme::line()).children(c.iter().map(|c| div().flex_none().w(px(150.)).px(px(8.)).py(px(5.)).truncate().child(c.clone()))).into_any_element(),
                        }); }
                        if v.is_empty() { v.push(div().text_color(theme::t3()).child("There is no text in this file.").into_any_element()); }
                        div().id("office").size_full().overflow_scroll().px(px(20.)).pb(px(30.)).text_color(theme::t2()).children(v).into_any_element()
                    }
                    Body::Sound(s) => {
                        let (at, on) = (s.player.get_pos(), !s.player.is_paused() && !s.player.empty());
                        div().size_full().flex().flex_col().items_center().justify_center().gap(px(16.)).child(div().text_color(theme::t1()).child(name_of(&d.path).to_string()))
                            .children(s.long.map(|l| div().w(px(280.)).h(px(4.)).rounded(px(2.)).bg(theme::plate3()).child(div().h_full().rounded(px(2.)).bg(theme::accent()).w(relative((at.as_secs_f32() / l.as_secs_f32().max(0.1)).min(1.))))))
                            .child(div().text_color(theme::t3()).child(match s.long { Some(l) => format!("{} / {}", clock(at.min(l)), clock(l)), None => clock(at) }))
                            .child(Self::button("play", if on { "Pause" } else { "Play" }).on_click(cx.listener(|t, _, _, cx| t.play(cx)))).into_any_element()
                    }
                    Body::Note(n) => div().size_full().flex().flex_col().items_center().justify_center().gap(px(14.)).text_color(theme::t3()).child(n.clone()).child(Self::button("ext", "Open with its own app").on_click(cx.listener(move |_, _, _, cx| ask(cx, "rl-open-file", vec![json!(p3)]).detach()))).into_any_element(),
                };
                div().flex_1().min_h_0().flex().flex_col().child(bar).child(div().flex_1().min_h_0().child(body)).into_any_element()
            }
        } };
        div().size_full().flex().on_key_down(cx.listener(|t, e: &KeyDownEvent, _, cx| if e.keystroke.key == "s" && e.keystroke.modifiers.secondary(cx) { t.save(cx) }))
            .on_drop(cx.listener(|t, p: &ExternalPaths, window, cx| t.dropped(p.paths(), window, cx)))
            .child(side).child(div().flex_1().min_w_0().h_full().flex().flex_col().children((!self.tabs.is_empty()).then_some(tabs)).child(main))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn patches_parse() {
        let p = patch("a.js", "one\r\ntwo\r\nthree\r\n", "one\n2\nthree\n");
        assert!(p.contains("-two") && p.contains("+2") && !p.contains("-one"), "line endings are not a change: {p}");
        assert_eq!(DiffFile::parse(&p).unwrap().len(), 1);
        assert!(!DiffFile::parse(&patch("new.txt", "", "a\n")).unwrap().is_empty());
    }
    #[test]
    #[cfg(windows)]
    fn typed_paths() {
        assert_eq!(typed_path("\"C:\\a b\\c.rs\""), Some(("C:\\a b\\c.rs".into(), None)));
        assert_eq!(typed_path("C:/a/c.rs:12"), Some(("C:\\a\\c.rs".into(), Some(12))));
        assert_eq!(typed_path("D:\\"), Some(("D:\\".into(), None)));
        assert!(typed_path("src/nav").is_none() && typed_path("fn main: 3").is_none() && typed_path("\\\\server\\x").is_none());
    }
    #[test]
    fn dragging() {
        let d = |rel: &str, dir| Dragged { at: ("C:\\p".into(), rel.into()), name: String::new(), dir };
        let to = |rel: &str| ("C:\\p".to_string(), rel.to_string());
        assert!(d("a/b", true).fits(&to("")) && d("a/b", true).fits(&to("c")) && d("a/b", true).fits(&to("a/bc")));
        assert!(!d("a/b", true).fits(&to("a")) && !d("a/b", true).fits(&to("a/b")) && !d("a/b", true).fits(&to("a/b/c")) && !d("x", false).fits(&to("")));
        // between two folders of the list, also when one is inside the other
        assert!(d("x", false).fits(&("D:\\q".into(), "".into())) && !d("a", true).fits(&("C:\\p\\a\\b".into(), "".into())) && !d("a/x", false).fits(&("c:\\P\\a".into(), "".into())));
        assert_eq!(moved_path("C:\\p\\a\\x.rs", "C:\\p\\a", "C:\\p\\b\\a").as_deref(), Some("C:\\p\\b\\a\\x.rs"));
        assert_eq!(moved_path("C:\\p\\ab.rs", "C:\\p\\a", "C:\\p\\b\\a"), None);
    }
    #[test]
    fn questions() {
        assert_eq!(about("src/a.rs", 3, 4, "x\ny\n"), "In `src/a.rs` (lines 3–4):\n```rs\nx\ny\n```\n");
        assert!(about("a", 1, 1, "x").contains("(line 1)"));
        assert!(same("C:\\A\\b.txt", "c:/a/B.txt"));
        assert_eq!(name_of("C:\\a\\b\\"), "b");
    }
}
