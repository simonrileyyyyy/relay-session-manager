// One of Claude's panels as a card over the message box. Clicks become the keys Claude expects,
// and the screen is read again after every key, so nothing is pressed on the wrong row.
use super::backend::send;
use super::panel::{parse, Block, Line, Panel};
use super::rewind::{stage, Stage};
use std::cell::Cell;
use std::rc::Rc;
use super::terminal::TermView;
use super::theme::{self, Heading};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::input::{Input, InputEvent, InputState};
use serde_json::json;
use std::time::{Duration, Instant};

pub struct Card {
    term: Entity<TermView>,
    /// What is shown, and what the screen says right now: for a moment they may differ.
    pub panel: Option<Panel>,
    real: Option<Panel>,
    lost: Option<Instant>,
    aim: Option<Aim>,
    /// The row the arrow keys sent so far lead to.
    nudged: Option<(usize, String)>,
    /// The panel the text boxes were set up for.
    set_for: Option<String>,
    rev: u64,
    /// Relay is answering this panel itself: nothing of it is shown.
    quiet: bool,
    text: Entity<InputState>,
    search: Entity<InputState>,
    typed: Option<Instant>,
    chain: Option<Task<()>>,
    scroll: ScrollHandle,
    /// The arrow went to another row: it has to be in view.
    follow: Rc<Cell<bool>>,
    was_on: Option<(usize, String)>,
    pub focus: FocusHandle,
    /// Claude's "Rewind": how many messages like the chosen one come after it.
    pub later: usize,
    /// You are choosing what to restore, or just did: the row the arrow was on, and when it was last there.
    pub undo: Option<(String, Instant)>,
    _subs: Vec<Subscription>,
}
/// The row you went to, shown before Claude has drawn it.
struct Aim { key: String, nth: usize, at: Instant, chosen: bool }
/// Claude redraws in pieces: a panel that is gone for less than this was never gone.
const BLINK: Duration = Duration::from_millis(130);
pub struct Moved;
impl EventEmitter<Moved> for Card {}

fn bytes(k: &str) -> Option<String> {
    Some(match k {
        "enter" | "return" => "\r".into(), "esc" => "\x1b".into(), "space" => " ".into(), "tab" => "\t".into(), "shift+tab" => "\x1b[Z".into(),
        _ => match k.strip_prefix("ctrl+") {
            Some(r) => { let mut c = r.chars(); let a = c.next()? as u8 - 96; let mut s = String::from(a as char); if c.next() == Some(' ') { s.extend(c.next()); } s }
            None if k.len() == 1 && k.chars().all(|c| c.is_ascii_lowercase()) => k.into(),
            None => return None,
        },
    })
}
fn cap(s: &str) -> String { let mut c = s.chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() }

/// The keys go out and the screen is read until it answers.
struct Hand<'a> { card: WeakEntity<Card>, cx: &'a mut AsyncApp }
impl Hand<'_> {
    async fn wait(&self, ms: u64) { self.cx.background_executor().timer(Duration::from_millis(ms)).await; }
    fn read(&mut self) -> Option<Panel> { self.card.update(self.cx, |c, cx| { c.read(cx); c.real.clone() }).ok().flatten() }
    fn rev(&mut self) -> u64 { self.card.update(self.cx, |c, cx| c.term.read(cx).rev).unwrap_or(0) }
    fn send(&mut self, k: &str) { let _ = self.card.update(self.cx, |c, cx| send("terminal-input", vec![json!(c.term.read(cx).id), json!(k)])); }
    /// Arrow keys go out without waiting; before anything else the screen has to catch up with them.
    async fn settle(&mut self) {
        let Some((nth, key)) = self.card.update(self.cx, |c, _| c.nudged.take()).ok().flatten() else { return };
        for _ in 0..24 {
            self.wait(25).await;
            if self.read().is_none_or(|p| p.rows().get(nth).is_some_and(|r| r.cur && r.key == key)) { break; }
        }
        let mut seen = self.rev();
        for _ in 0..10 { self.wait(50).await; let now = self.rev(); if now == seen { break; } seen = now; }
    }
    async fn step(&mut self, keys: &str, max: u64) -> Option<Panel> {
        self.settle().await;
        let before = self.read();
        self.send(keys);
        for _ in 0..max / 25 { self.wait(25).await; if self.read() != before { break; } }
        // Claude redraws in several pieces: go on only when the screen has been still for a moment
        let mut seen = self.rev();
        for _ in 0..10 { self.wait(50).await; let now = self.rev(); if now == seen { break; } seen = now; }
        self.read()
    }
    /// What you chose is done, or could not be reached.
    fn free(&mut self) { let _ = self.card.update(self.cx, |c, cx| { c.aim = None; cx.notify(); }); }
    /// Walks the cursor to a row, checking the screen after every key.
    async fn go(&mut self, key: &str, id: &str, nth: usize) -> Option<Panel> {
        let names = |p: &Panel| p.rows().iter().map(|r| r.key.clone()).collect::<Vec<_>>();
        self.settle().await;
        let mut p = self.read()?;
        // two rows with the same name: only trust the position while the list stands still
        let twins = p.rows().iter().filter(|r| r.key == key).count() > 1;
        let list0 = names(&p);
        let mut stuck = 0;
        for _ in 0..80 {
            if p.side || p.id != id { return None; }
            let at = p.rows().iter().position(|r| r.cur);
            let to = if twins { (names(&p) == list0).then_some(nth) } else { p.rows().iter().position(|r| r.key == key) }?;
            if at == Some(to) && p.in_list { return Some(p); }
            let was = (at, p.in_list);
            let down = !p.in_list || at.is_none_or(|a| to > a);
            p = self.step(if down { "\x1b[B" } else { "\x1b[A" }, 400).await?;
            stuck = if (p.rows().iter().position(|r| r.cur), p.in_list) == was { stuck + 1 } else { 0 };
            if stuck > 2 { return None; }
        }
        None
    }
}

impl Card {
    pub fn new(term: Entity<TermView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("Type your own answer…"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subs = vec![
            cx.subscribe_in(&text, window, |c, _, e: &InputEvent, window, cx| if matches!(e, InputEvent::PressEnter { .. }) { c.answer(window, cx); }),
            cx.subscribe(&search, |c, _, e: &InputEvent, _| if matches!(e, InputEvent::Change) { c.typed = Some(Instant::now()); }),
        ];
        Self { term, panel: None, real: None, lost: None, aim: None, nudged: None, set_for: None, rev: u64::MAX, quiet: false, text, search, typed: None, chain: None, scroll: ScrollHandle::new(), follow: Rc::default(), was_on: None, later: 0, undo: None, focus: cx.focus_handle(), _subs: subs }
    }
    fn read(&mut self, cx: &mut Context<Self>) {
        let t = self.term.read(cx);
        if t.rev == self.rev { return; }
        self.rev = t.rev;
        let mut p = parse(&t.styled(0));
        // a panel taller than the window (/usage): its top has scrolled out of view
        if p.is_none() && !t.screen().iter().any(|l| l.trim_start().starts_with("─────")) { p = parse(&t.styled(120)); }
        match p.as_ref().and_then(stage) {
            Some(Stage::List { at, seen, .. }) => {
                self.undo = None;
                let row = seen.iter().find(|s| s.0 == at).map(|s| &s.1);
                if !self.quiet { self.later = seen.iter().filter(|s| s.0 < at && Some(&s.1) == row).count(); }
            }
            Some(Stage::What(row)) => self.undo = Some((row, Instant::now())),
            None => {}
        }
        if self.quiet { p = None; }
        self.real = p.clone();
        if p.is_none() && self.panel.is_some() && !self.quiet {
            if self.lost.get_or_insert_with(Instant::now).elapsed() < BLINK { self.rev = u64::MAX; return; }
        }
        self.lost = None;
        if p != self.panel {
            let there = |a: &Aim| !a.chosen && p.as_ref().is_some_and(|p| p.rows().get(a.nth).is_some_and(|r| r.cur && r.key == a.key));
            if p.as_ref().map(|p| &p.id) != self.panel.as_ref().map(|p| &p.id) || self.aim.as_ref().is_some_and(there) { self.aim = None; }
            self.panel = p;
            cx.emit(Moved);
            cx.notify();
        }
    }
    fn chosen(&self) -> bool { self.aim.as_ref().is_some_and(|a| a.chosen) }
    fn aim_at(&mut self, nth: usize, key: String, chosen: bool, cx: &mut Context<Self>) { self.aim = Some(Aim { key, nth, at: Instant::now(), chosen }); cx.notify(); }
    /// An arrow key in a list: the row lights up at once and the key goes straight to Claude.
    fn nudge(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.panel.as_ref().filter(|p| p.in_list && !p.side) else { return false };
        let rows = p.rows();
        let Some(at) = self.aim.as_ref().map(|a| a.nth).or_else(|| rows.iter().position(|r| r.cur)) else { return false };
        // past the end each list does its own thing: that is for Claude to show
        let Some(to) = (if down { Some(at + 1) } else { at.checked_sub(1) }).filter(|i| rows.get(*i).is_some_and(|r| !r.free)) else { return false };
        let key = rows[to].key.clone();
        self.aim_at(to, key.clone(), false, cx);
        self.queue(cx, async move |h| {
            let _ = h.card.update(h.cx, |c, _| c.nudged = Some((to, key)));
            h.send(if down { "\x1b[B" } else { "\x1b[A" });
            h.wait(20).await;
        });
        true
    }
    pub fn quiet(&self) -> bool { self.quiet }
    pub fn set_quiet(&mut self, on: bool, cx: &mut Context<Self>) {
        self.quiet = on;
        self.rev = u64::MAX;
        self.read(cx);
        cx.notify();
    }
    /// Called several times a second for the session on screen.
    pub fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read(cx);
        if self.aim.as_ref().is_some_and(|a| a.at.elapsed() > Duration::from_millis(if a.chosen { 8000 } else { 900 })) { self.aim = None; cx.notify(); }
        let now = self.panel.as_ref().map(|p| p.id.clone());
        if self.set_for != now {
            self.set_for = now;
            let ph = match &self.panel { Some(p) if p.side => "Ask a side question…".into(), Some(p) => p.input.as_ref().filter(|i| !i.placeholder.is_empty()).map(|i| i.placeholder.clone()).unwrap_or("Type your own answer…".into()), None => String::new() };
            let sph = self.panel.as_ref().and_then(|p| p.search.as_ref()).map(|s| (cap(&s.placeholder), s.value.clone())).unwrap_or_default();
            self.text.update(cx, |t, cx| { t.set_value("", window, cx); t.set_placeholder(ph, window, cx); });
            self.search.update(cx, |t, cx| { t.set_value(sph.1, window, cx); t.set_placeholder(sph.0, window, cx); });
            self.typed = None;
            self.scroll.set_offset(point(px(0.), px(0.)));
            // the arrows work on the card, unless you are typing in the terminal
            if self.panel.is_some() && !self.term.read(cx).focus.is_focused(window) { window.focus(&self.focus, cx); }
        }
        if self.typed.is_some_and(|t| t.elapsed() > Duration::from_millis(160)) { self.typed = None; self.find(cx); }
    }
    /// One action after another, never two at once.
    fn queue(&mut self, cx: &mut Context<Self>, f: impl AsyncFnOnce(&mut Hand<'_>) + 'static) {
        let prev = self.chain.take();
        self.chain = Some(cx.spawn(async move |card, cx| { if let Some(p) = prev { p.await; } f(&mut Hand { card, cx }).await; }));
    }
    fn row(&mut self, i: usize, extra: Option<String>, cx: &mut Context<Self>) {
        if self.chosen() { return; }
        let Some((id, r, enter)) = self.panel.as_ref().and_then(|p| { let r = (*p.rows().get(i)?).clone(); Some((p.id.clone(), r.clone(), p.press_for(&r) == "\r")) }) else { return };
        if extra.is_none() { self.aim_at(i, r.key.clone(), enter, cx); }
        self.queue(cx, async move |h| {
            let Some(p) = h.go(&r.key, &id, i).await else { return h.free() };
            if let Some(t) = extra { h.send(&t); h.wait(200).await; h.send("\r"); h.wait(200).await; return; }
            let k = p.rows().iter().find(|x| x.key == r.key).map(|x| p.press_for(x)).unwrap_or("\r");
            let was = Some(p);
            // it stays marked as chosen while Claude is still busy with it
            if h.step(k, 700).await != was || k != "\r" { h.free(); }
        });
    }
    fn tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let bare = |t: &str| t.trim_end_matches(" ✔").to_string();
        let Some(want) = self.panel.as_ref().and_then(|p| p.tabs.as_ref()?.0.get(i).map(|t| bare(t))) else { return };
        self.queue(cx, async move |h| {
            let mut now = h.read();
            for _ in 0..24 {
                let Some(p) = &now else { return };
                let Some((items, on)) = &p.tabs else { return };
                let Some(to) = items.iter().position(|t| bare(t) == want) else { return };
                if to == *on { return; }
                let k = if p.has("←/→", &["switch"]) { if to > *on { "\x1b[C" } else { "\x1b[D" } } else if p.has("↑", &["switch"]) { "\x1b[A" } else if p.has("esc", &["clear", "go back"]) { "\x1b" } else { "\t" };
                now = h.step(k, 500).await;
            }
        });
    }
    fn find(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).value().to_string();
        self.queue(cx, async move |h| {
            let Some(mut p) = h.read() else { return };
            let Some(s) = p.search.clone() else { return };
            if s.value == text { return; }
            if !s.focused {
                if p.has("/", &["search"]) { p = match h.step("/", 700).await { Some(p) => p, None => return }; }
                else if p.has("↓", &["navigate"]) && p.has("←/→", &["switch"]) { p = match h.step("\x1b[B", 700).await { Some(p) => p, None => return }; } // on the tabs: the search box is one down
            }
            let Some(old) = p.search.map(|s| s.value) else { return };
            let same = old.chars().zip(text.chars()).take_while(|(a, b)| a == b).count();
            h.step(&("\x7f".repeat(old.chars().count() - same) + &text.chars().skip(same).collect::<String>()), 700).await;
        });
    }
    fn more(&mut self, d: i32, cx: &mut Context<Self>) {
        let Some((id, i, key)) = self.panel.as_ref().and_then(|p| { let r = p.rows(); let i = if d > 0 { r.len().checked_sub(1)? } else { 0 }; Some((p.id.clone(), i, r.get(i)?.key.clone())) }) else { return };
        self.queue(cx, async move |h| if h.go(&key, &id, i).await.is_some() { for _ in 0..8 { h.step(if d > 0 { "\x1b[B" } else { "\x1b[A" }, 250).await; } });
    }
    fn press(&mut self, k: String, cx: &mut Context<Self>) { self.queue(cx, async move |h| { h.step(&k, 700).await; }); }
    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.text.read(cx).value().trim().to_string();
        let Some(p) = &self.panel else { return };
        let (side, input, free) = (p.side, p.input.as_ref().map(|i| i.value.chars().count()), p.rows().iter().position(|r| r.free));
        if v.is_empty() && input.is_none() { return; }
        self.text.update(cx, |t, cx| t.set_value("", window, cx));
        if side { self.queue(cx, async move |h| { h.send(&v); h.wait(200).await; h.send("\r"); }); }
        else if let Some(n) = input { self.queue(cx, async move |h| { if n > 0 { h.send(&"\x7f".repeat(n)); } h.wait(60).await; h.send(&v); h.wait(200).await; h.step("\r", 700).await; }); }
        else if let Some(i) = free { self.row(i, Some(v), cx); }
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        self.queue(cx, async move |h| {
            let mut p = h.read();
            if p.as_ref().is_some_and(|p| p.side) { h.step("\x18x", 700).await; return; }
            for _ in 0..6 { if p.is_none() { return; } p = h.step("\x1b", 900).await; }
        });
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) { self.stroke(&e.keystroke, window, cx); }
    pub fn stroke(&mut self, e: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let k = e.key.as_str();
        if e.modifiers.control || e.modifiers.alt { return; }
        let typing = !self.focus.is_focused(window);
        let b = match k {
            "escape" => "\x1b", "up" => "\x1b[A", "down" => "\x1b[B",
            "left" if !typing => "\x1b[D", "right" if !typing => "\x1b[C", "enter" if !typing => "\r", "space" if !typing => " ",
            "tab" if !typing => if e.modifiers.shift { "\x1b[Z" } else { "\t" },
            n if !typing && n.len() == 1 => {
                let n = n.parse::<u32>().ok();
                if let Some(i) = n.and_then(|n| self.panel.as_ref()?.rows().iter().position(|r| r.n == Some(n) && !r.free)) { self.row(i, None, cx); cx.stop_propagation(); }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        if self.chosen() && b != "\x1b" { return; }
        if matches!(k, "up" | "down") && self.nudge(k == "down", cx) { return; }
        // Enter on a row is the same as clicking it
        if b == "\r" {
            let at = self.panel.as_ref().filter(|p| p.in_list).and_then(|p| { let l = p.rows(); let i = self.aim.as_ref().map(|a| a.nth).or_else(|| l.iter().position(|r| r.cur))?; l.get(i).filter(|r| !r.free && p.press_for(r) == "\r").map(|_| i) });
            if let Some(i) = at { return self.row(i, None, cx); }
        }
        // never on another row than the one that is lit
        if let Some(i) = self.aim.as_ref().filter(|_| matches!(b, "\r" | " ")).map(|a| a.nth) {
            let Some((id, key)) = self.panel.as_ref().and_then(|p| Some((p.id.clone(), p.rows().get(i)?.key.clone()))) else { return };
            return self.queue(cx, async move |h| if h.go(&key, &id, i).await.is_some() { h.step(b, 700).await; });
        }
        self.press(b.into(), cx);
    }
    fn field(&self, i: &Entity<InputState>) -> Div { div().h(px(40.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(theme::inset()).border_1().border_color(theme::line2()).child(div().flex_1().min_w_0().child(Input::new(i).appearance(false).bordered(false))) }
    fn button(id: impl Into<ElementId>, label: &str, main: bool) -> Stateful<Div> {
        div().id(id).h(px(36.)).px(px(14.)).flex().items_center().gap(px(8.)).rounded(px(5.)).cursor_pointer().label(px(15.)).bg(if main { theme::paper() } else { theme::plate3() }).text_color(if main { theme::ink() } else { theme::t1() }).hover(|s| s.opacity(0.88)).child(theme::up(label))
    }
    fn mono(l: &[String]) -> Div { div().p(px(10.)).rounded(px(5.)).bg(theme::inset()).font_family(theme::MONO).text_size(px(13.)).line_height(px(18.)).text_color(theme::t2()).child(l.join("\n")) }
    fn block(&self, b: &Block, n: &mut usize, cx: &mut Context<Self>) -> AnyElement {
        match b {
            Block::Head(t) => div().label(px(16.)).text_color(theme::t1()).child(theme::up(t)).into_any_element(),
            Block::Text(t) => div().text_color(theme::t2()).child(t.clone()).into_any_element(),
            Block::Pairs(l, _) => div().flex().flex_col().gap(px(4.)).children(l.iter().map(|(k, v)| div().flex().gap(px(14.)).child(div().flex_none().w(px(150.)).text_color(theme::t3()).child(k.clone())).child(div().flex_1().min_w_0().text_color(theme::t1()).child(v.clone())))).into_any_element(),
            Block::Meter(p, t) => div().child(div().h(px(6.)).rounded(px(2.)).bg(theme::plate3()).child(div().h_full().rounded(px(2.)).bg(theme::paper()).w(relative((*p).min(100) as f32 / 100.)))).child(div().pt(px(4.)).text_size(px(14.)).text_color(theme::t3()).child(t.clone())).into_any_element(),
            Block::Qr(l) => div().flex().child(div().p(px(12.)).bg(theme::paper()).text_color(theme::ink()).font_family(theme::MONO).text_size(px(10.)).line_height(px(12.)).child(l.join("\n"))).into_any_element(),
            Block::Pre(l) | Block::Code(l) => div().id("pre").overflow_x_scroll().child(Self::mono(l)).into_any_element(),
            Block::Rows(l) => div().flex().flex_col().gap(px(2.)).children(l.iter().map(|x| match x {
                Line::Head(t) => div().pt(px(8.)).pb(px(2.)).px(px(10.)).label(px(14.)).text_color(theme::t3()).child(theme::up(t)).into_any_element(),
                Line::More(d, t) => { let d = *d; div().id(("more", (d + 1) as usize)).h(px(30.)).px(px(10.)).flex().items_center().rounded(px(5.)).cursor_pointer().text_color(theme::t3()).hover(|s| s.bg(theme::plate2())).child(t.clone()).on_click(cx.listener(move |c, _, _, cx| c.more(d, cx))).into_any_element() }
                Line::Row(r) => {
                    let i = *n; *n += 1;
                    let aimed = self.aim.as_ref().filter(|a| a.nth == i);
                    let (cur, taken) = (if self.aim.is_some() { aimed.is_some() } else { r.cur }, aimed.is_some_and(|a| a.chosen));
                    if r.free { return self.field(&self.text).into_any_element(); }
                    div().id(("row", i)).relative().flex().items_center().gap(px(10.)).min_h(px(38.)).py(px(6.)).px(px(10.)).rounded(px(5.)).cursor_pointer().when(cur, |d| d.bg(theme::plate3())).when(self.chosen() && !taken, |d| d.opacity(0.4)).hover(|s| s.bg(theme::plate3()))
                        .children(r.boxed.then(|| div().flex_none().size(px(16.)).rounded(px(3.)).border_1().border_color(if r.on { theme::accent() } else { theme::t4() }).when(r.on, |d| d.bg(theme::accent()))))
                        .children(r.n.map(|n| div().flex_none().w(px(16.)).label(px(15.)).text_color(theme::t4()).child(n.to_string())))
                        .child(div().flex_1().min_w_0().child(div().text_color(theme::t1()).font_weight(FontWeight::MEDIUM).child(r.label.clone())).children((!r.desc.is_empty()).then(|| div().text_size(px(14.)).line_height(px(20.)).text_color(theme::t3()).child(r.desc.clone()))))
                        .children(r.now.then(|| div().flex_none().label(px(13.)).text_color(theme::accent()).child(theme::up("Current"))))
                        .children((!r.meta.is_empty()).then(|| div().flex_none().max_w(relative(0.5)).truncate().text_color(theme::t3()).child(r.meta.clone())))
                        .children(cur.then(|| {
                            let (follow, scroll) = (self.follow.clone(), self.scroll.clone());
                            div().absolute().inset_0().child(canvas(move |b, window, _| if follow.take() {
                                let (v, mut o) = (scroll.bounds(), scroll.offset());
                                if v.size.height <= px(0.) { return; }
                                if b.bottom() > v.bottom() { o.y -= b.bottom() - v.bottom(); } else if b.top() < v.top() { o.y += v.top() - b.top(); } else { return; }
                                scroll.set_offset(o);
                                window.refresh();
                            }, |_, _, _, _| {}).size_full())
                        }))
                        .children(taken.then(|| svg().path("ui/diao.svg").flex_none().size(px(14.)).text_color(theme::accent()).with_animation("taken", Animation::new(Duration::from_millis(1100)).repeat(), |v, t| v.with_transformation(Transformation::rotate(percentage(t))))))
                        .on_click(cx.listener(move |c, _, _, cx| c.row(i, None, cx))).into_any_element()
                }
            })).into_any_element(),
        }
    }
}

impl Render for Card {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(p) = self.panel.clone() else { self.was_on = None; return div().into_any_element() };
        let rows = p.rows();
        let on = self.aim.as_ref().map(|a| (a.nth, a.key.clone())).or_else(|| rows.iter().position(|r| r.cur).map(|i| (i, rows[i].key.clone())));
        if on != self.was_on { self.was_on = on; self.follow.set(true); }
        let mut n = 0;
        let body: Vec<_> = p.blocks.iter().map(|b| self.block(b, &mut n, cx)).collect();
        let enter = p.hint("enter").map(|h| cap(&h.desc));
        let boxes = rows.iter().find(|r| r.boxed).is_some_and(|r| p.press_for(r) == " ");
        let mut foot: Vec<AnyElement> = vec![];
        if p.slider { for (id, l, k) in [("lower", "Lower", "\x1b[D"), ("higher", "Higher", "\x1b[C")] { foot.push(Self::button(id, l, false).on_click(cx.listener(move |c, _, _, cx| c.press(k.into(), cx))).into_any_element()); } }
        if !p.side && p.input.is_none() && (enter.is_none() && p.hints.is_empty() || enter.is_some() && (rows.is_empty() || boxes)) { foot.push(Self::button("go", enter.as_deref().unwrap_or("Continue"), true).on_click(cx.listener(|c, _, _, cx| c.press("\r".into(), cx))).into_any_element()); }
        for (i, h) in p.hints.iter().enumerate() {
            if ["enter", "esc", "/"].contains(&h.key.as_str()) || h.desc.to_lowercase().contains("edit in notepad") || h.desc.contains("$EDITOR") { continue; }
            if h.key == "space" && rows.iter().any(|r| p.press_for(r) == " ") { continue; }
            if let Some(b) = bytes(&h.key) { foot.push(Self::button(("hint", i), &h.desc, false).on_click(cx.listener(move |c, _, _, cx| c.press(b.clone(), cx))).into_any_element()); }
        }
        if let Some(e) = p.hint("esc") { foot.push(Self::button("esc", &e.desc, false).on_click(cx.listener(|c, _, _, cx| c.press("\x1b".into(), cx))).into_any_element()); }
        div().track_focus(&self.focus).capture_key_down(cx.listener(Self::key)).px(px(24.)).pb(px(18.)).pt(px(8.)).child(div().rounded(px(6.)).bg(theme::plate()).border_1().border_color(if p.ask { theme::accent().opacity(0.5) } else { theme::line2() })
            .child(div().h(px(36.)).pl(px(16.)).pr(px(6.)).flex().items_center().gap(px(8.)).border_b_1().border_color(theme::line()).child(svg().path("ui/dia.svg").size(px(10.)).text_color(if p.ask { theme::accent() } else { theme::t3() }))
                .child(div().flex_1().label(px(14.)).text_color(if p.ask { theme::accent() } else { theme::t3() }).child(if p.ask { "NEEDS YOU" } else { "CLAUDE CODE" }))
                .child(div().id("x").size(px(28.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(svg().path("ui/x.svg").size(px(12.)).text_color(theme::t2())).on_click(cx.listener(|c, _, _, cx| c.close(cx)))))
            .child(div().p(px(16.)).flex().flex_col().gap(px(12.))
                .children(p.sub.clone().map(|s| div().text_size(px(14.)).text_color(theme::t3()).child(s)))
                .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::t1()).child(p.title.clone()))
                .children(p.tabs.clone().map(|(t, on)| div().flex().flex_wrap().gap(px(4.)).children(t.into_iter().enumerate().map(|(i, t)| {
                    div().id(("tab", i)).h(px(30.)).px(px(12.)).flex().items_center().rounded(px(4.)).cursor_pointer().label(px(15.)).when(i == on, |d| d.bg(theme::paper()).text_color(theme::ink())).when(i != on, |d| d.text_color(theme::t3()).hover(|s| s.bg(theme::plate3()))).child(theme::up(&t)).on_click(cx.listener(move |c, _, _, cx| c.tab(i, cx)))
                }))))
                .children(p.search.is_some().then(|| self.field(&self.search)))
                .child(div().id("body").max_h((window.viewport_size().height * 0.45).max(px(160.))).overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().gap(px(10.)).children(body))
                .children((p.side || p.input.is_some()).then(|| self.field(&self.text)))
                .children((!foot.is_empty()).then(|| div().flex().flex_wrap().gap(px(8.)).children(foot))))).into_any_element()
    }
}
