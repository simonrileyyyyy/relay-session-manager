//! Agents Claude has running: the list that stays by the message box, and the way to Claude Code's own list
//! under its input (Down opens it, Enter shows an agent, Esc stops the one that is shown).
use super::app::{typed_text, Relay};
use super::backend::send;
use super::theme::{self, *};
use gpui::prelude::*;
use super::chat::ChatView;
use super::menu::ContextMenuExt as _;
use gpui::{percentage, Transformation, div, px, svg, pulsating_between, Animation, AnimationExt as _, AnyElement, AsyncApp, Context, Entity, SharedString, Subscription, WeakEntity, Window};
use serde_json::json;
use std::time::Duration;

/// A running agent, from the files Claude keeps for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Live { pub tool: String, pub kind: String, pub desc: String, pub now: String, pub since: String, pub secs: u64, pub tokens: u64 }
/// The agent whose own conversation is shown in place of the chat of `id`.
pub struct Seen { pub id: String, pub tool: String, name: String, pub chat: Entity<ChatView>, _sub: Subscription }
pub enum Do { Say(String), Stop }

/// One line of Claude's list. The first is always "main", the chat itself.
#[derive(Debug, PartialEq)]
pub struct Row { pub picked: bool, pub shown: bool, pub over: bool }
pub fn rows(screen: &[String]) -> Vec<Row> {
    static ROW: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^\s*(❯\s*)?([^\s\w❯>$#\-*])\s+(\S.*)$").unwrap());
    let read = |l: &String| ROW.captures(l).map(|c| (c.get(1).is_some(), c[2].to_string(), c[3].trim().to_string()));
    let Some(at) = screen.iter().rposition(|l| read(l).is_some_and(|r| (r.2 == "main" || r.2.starts_with("main  ")) && "●○◯⏺◉⬤".contains(&r.1))) else { return vec![] };
    screen[at..].iter().map_while(read).map(|(picked, dot, text)| Row { picked, shown: "●⏺◉⬤".contains(&dot), over: ["stopped ·", "done ·", "failed ·"].iter().any(|w| text.contains(w)) }).collect()
}
/// The name on the edge of the input while an agent is shown.
pub fn tag(screen: &[String]) -> Option<String> {
    screen.iter().rev().filter(|l| l.contains("──")).nth(1).map(|l| l.trim().trim_matches('─').trim().to_string()).filter(|t| !t.is_empty() && !t.contains("──"))
}
fn same(tag: &str, desc: &str) -> bool {
    let (t, d) = (tag.trim(), desc.split_whitespace().collect::<Vec<_>>().join(" "));
    match t.strip_suffix('…') { Some(t) => !t.is_empty() && d.starts_with(t.trim_end()), None => t == d }
}
pub fn short(n: u64) -> String { if n < 1000 { n.to_string() } else if n < 1_000_000 { format!("{}k", (n + 500) / 1000) } else { format!("{:.1}M", n as f64 / 1e6) } }
pub fn time(s: u64) -> String { if s < 60 { format!("{s}s") } else if s < 3600 { format!("{}m {:02}s", s / 60, s % 60) } else { format!("{}h {:02}m", s / 3600, s / 60 % 60) } }

/// Works Claude's list for one session, always looking at the screen before the next key.
pub struct Hand { pub id: String, pub this: WeakEntity<Relay>, pub cx: AsyncApp }
impl Hand {
    async fn wait(&self, ms: u64) { self.cx.background_executor().timer(Duration::from_millis(ms)).await }
    fn put(&self, s: &str) { send("terminal-input", vec![json!(self.id), json!(s)]) }
    fn screen(&self) -> Vec<String> { self.this.read_with(&self.cx, |t, cx| t.rows(&self.id, cx)).unwrap_or_default() }
    async fn until(&self, ms: u64, ok: impl Fn(&[String]) -> bool) -> bool {
        for _ in 0..ms / 50 { if ok(&self.screen()) { return true; } self.wait(50).await; }
        false
    }
    async fn show(&self, n: usize) -> bool {
        let picked = |s: &[String]| rows(s).iter().position(|r| r.picked);
        if picked(&self.screen()).is_none() { self.put("\x1b[B"); if !self.until(1200, |s| picked(s).is_some()).await { return false; } }
        for _ in 0..80 {
            let s = self.screen();
            let Some(at) = picked(&s) else { return false };
            if at == n {
                self.put("\r");
                return self.until(1500, |s| rows(s).get(n).is_some_and(|r| r.shown)).await;
            }
            self.put(if at < n { "\x1b[B" } else { "\x1b[A" });
            if !self.until(1000, |s| picked(s).is_some_and(|p| p != at)).await { return false; }
        }
        false
    }
    /// Takes the cursor out of the list, back to the input.
    async fn leave(&self) { if rows(&self.screen()).iter().any(|r| r.picked) { self.put("\x1b"); self.until(800, |s| !rows(s).iter().any(|r| r.picked)).await; } }
    /// Back to the chat itself, if an agent is shown.
    pub async fn home(&self) -> bool {
        let away = |s: &[String]| rows(s).iter().skip(1).any(|r| r.shown);
        for _ in 0..3 { if !away(&self.screen()) { break; } self.show(0).await; }
        self.leave().await;
        !away(&self.screen())
    }
    /// `nth`: which of the running agents it is, oldest first.
    pub async fn agent(&self, desc: &str, nth: usize, what: Do) -> Result<(), &'static str> {
        let list = rows(&self.screen());
        if list.is_empty() { return Err("Claude's list of agents is not on the screen. Try it in the Terminal view."); }
        // Claude renames agents in its list while they work, but the edge of the input keeps the real name
        let live: Vec<usize> = (1..list.len()).filter(|i| !list[*i].over).collect();
        let first = live.get(nth).copied();
        let mut found = false;
        for n in first.into_iter().chain(live.into_iter().filter(|i| Some(*i) != first)) {
            if self.show(n).await && self.until(500, |s| tag(s).is_some_and(|t| same(&t, desc))).await { found = true; break; }
        }
        let out = if !found { Err("That agent is not running any more") } else { self.leave().await; match what {
            Do::Stop if self.until(600, |s| s.iter().rev().take(24).any(|l| l.contains("esc to stop"))).await => {
                self.put("\x1b");
                if self.until(3000, |s| rows(s).iter().skip(1).find(|r| r.shown).is_none_or(|r| r.over)).await { Ok(()) } else { Err("The agent did not stop. Try it in the Terminal view.") }
            }
            Do::Stop => Err("That agent is already done"),
            Do::Say(text) => {
                self.put(&if text.contains('\n') { format!("\x1b[200~{}\x1b[201~", text.replace("\x1b[201~", "").replace('\n', "\r")) } else { text.clone() });
                self.wait(250).await;
                let start: String = text.lines().next().unwrap_or("").chars().take(16).collect();
                let mut sent = false;
                for _ in 0..4 { self.put("\r"); if self.until(900, |s| !typed_text(s).starts_with(start.trim())).await { sent = true; break; } }
                if sent { Ok(()) } else { Err("The message may not have been sent. Check it in the Terminal view.") }
            }
        } };
        self.home().await;
        out
    }
    /// Claude asks for the keys twice.
    pub async fn stop_all(&self) {
        self.leave().await;
        for _ in 0..2 { self.put("\x18"); self.wait(100).await; self.put("\x0b"); self.wait(500).await; }
        self.home().await;
    }
}

impl Relay {
    pub fn crew(&self, id: &str, cx: &gpui::App) -> Vec<Live> {
        self.open.get(id).filter(|o| o.closed.is_none()).map(|o| o.chat.read(cx).crew(o.started.elapsed())).unwrap_or_default()
    }
    pub fn crew_do(&mut self, id: String, agent: Option<Live>, what: Do, window: &mut Window, cx: &mut Context<Self>) {
        if self.crewing.is_some() { return self.say("One moment, still busy with the last one", cx); }
        if self.asks(&id, cx) { return self.say("Answer Claude's question first", cx); }
        let nth = agent.as_ref().and_then(|a| self.crew(&id, cx).iter().position(|l| l.tool == a.tool)).unwrap_or(0);
        self.crewing = Some(id.clone());
        cx.notify();
        let told = match &what { Do::Say(t) => Some(t.clone()), Do::Stop => None };
        cx.spawn_in(window, async move |this, cx| {
            let hand = Hand { id: id.clone(), this: this.clone(), cx: (**cx).clone() };
            let r = match &agent { Some(a) => hand.agent(&a.desc, nth, what).await, None => { hand.stop_all().await; Ok(()) } };
            log::info!("[agents] {} {}: {r:?}", if told.is_some() { "message" } else { "stop" }, agent.as_ref().map(|a| a.desc.as_str()).unwrap_or("all"));
            let _ = this.update_in(cx, |t, window, cx| {
                t.crewing = None;
                match (r, told) {
                    (Err(e), told) => {
                        if let Some(text) = told.filter(|_| t.active.as_ref() == Some(&id) && t.composer.read(cx).value().is_empty()) { t.composer.update(cx, |c, cx| c.set_value(text, window, cx)); }
                        if let Some(s) = t.agent_on.as_ref().filter(|s| agent.as_ref().is_some_and(|a| a.tool == s.tool)) { s.chat.update(cx, |c, cx| c.unsent(cx)); }
                        t.say(e, cx);
                    }
                    (Ok(_), Some(text)) => if let (Some(o), Some(a)) = (t.open.get(&id), &agent) { o.chat.update(cx, |c, cx| c.told(&a.desc, &text, cx)); }
                    (Ok(_), None) => t.say(agent.as_ref().map(|a| format!("Stopped {}", a.desc)).unwrap_or("Stopped all agents".into()), cx),
                }
                if let Some(o) = t.open.get(&id) { o.chat.update(cx, |c, cx| c.poll_agents(cx)); }
                cx.notify();
            });
        }).detach();
    }
    /// The conversation on screen for a session: its own, or that of the agent you picked.
    pub fn chat_of(&self, id: &str) -> Option<Entity<ChatView>> {
        self.agent_on.as_ref().filter(|s| s.id == id).map(|s| s.chat.clone()).or_else(|| self.open.get(id).map(|o| o.chat.clone()))
    }
    /// Shows an agent's own conversation; while it runs, what you write goes to it.
    pub fn see(&mut self, tool: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, dir, chat)) = self.active.clone().and_then(|a| self.open.get(&a).map(|o| (a, o.sess.dir.clone(), o.chat.clone()))) else { return };
        let Some((file, name, _)) = chat.read(cx).agent(tool) else { return };
        if self.agent_on.as_ref().is_none_or(|s| s.id != id || s.tool != tool) {
            super::player::hush(cx);
            let chat = cx.new(|cx| ChatView::new(format!("{id}:{file}"), dir, cx));
            let _sub = cx.subscribe_in(&chat, window, Self::on_chat);
            self.agent_on = Some(Seen { id: id.clone(), tool: tool.into(), name, chat, _sub });
        }
        let live = self.crew(&id, cx).into_iter().find(|l| l.tool == tool);
        self.talk_to(live, window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
    }
    /// Back to the chat itself.
    pub fn see_main(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.agent_on.take().is_some() { super::player::hush(cx); if let Some(o) = self.active.as_ref().and_then(|a| self.open.get(a)) { o.chat.update(cx, |c, _| c.back()); } }
        self.talk_to(None, window, cx);
        self.composer.update(cx, |c, cx| c.focus(window, cx));
    }
    /// Up and Down in an empty box walk through the list, Esc goes back. True: the key was for this.
    pub fn crew_key(&mut self, k: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active.clone() else { return false };
        let seen = self.agent_on.as_ref().filter(|s| s.id == id).map(|s| s.tool.clone());
        let all = self.crew(&id, cx);
        let at = seen.as_ref().and_then(|t| all.iter().position(|l| l.tool == *t));
        let to = match (k, &seen) {
            ("escape", Some(_)) | ("up", Some(_)) if k == "escape" || at.is_none_or(|i| i == 0) => None,
            ("up", Some(_)) => at.map(|i| i - 1),
            ("down", _) if !all.is_empty() => Some(at.map_or(0, |i| (i + 1).min(all.len() - 1))),
            ("down", Some(_)) => return true,
            _ => return false,
        };
        match to { Some(i) => { let t = all[i].tool.clone(); self.see(&t, window, cx) } None => self.see_main(window, cx) }
        true
    }
    /// Above an agent's conversation: whose it is, and the way back.
    pub fn seen_bar(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let s = self.agent_on.as_ref().filter(|s| s.id == id)?;
        let live = self.crew(id, cx).into_iter().find(|l| l.tool == s.tool);
        let state = match &live {
            Some(l) => format!("{}{}", time(l.secs), if l.tokens > 0 { format!(" | {} tokens", short(l.tokens)) } else { String::new() }),
            None => self.open.get(id).and_then(|o| o.chat.read(cx).agent(&s.tool)).map(|a| a.2).filter(|w| !w.is_empty()).unwrap_or("Not running").into(),
        };
        Some(div().flex_none().h(px(40.)).px(px(24.)).flex().items_center().gap(px(10.)).border_b_1().border_color(theme::line())
            .child(div().id("to-main").flex_none().h(px(26.)).ml(px(-8.)).px(px(8.)).flex().items_center().gap(px(6.)).rounded(px(5.)).cursor_pointer().hover(|s| s.bg(theme::plate2())).label(px(14.)).text_color(theme::t2())
                .child(svg().path("ui/back.svg").size(px(11.)).text_color(theme::t3())).child(theme::up("Main chat")).on_click(cx.listener(|t, _, window, cx| t.see_main(window, cx))))
            .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).text_color(theme::t1()).child(s.name.clone()))
            .child(div().flex_none().text_size(px(13.)).text_color(if live.is_some() { theme::accent() } else { theme::t3() }).child(state)).into_any_element())
    }
    /// Who the next message goes to: `None` is Claude.
    pub fn talk_to(&mut self, a: Option<Live>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active.clone() else { return };
        let name = match &a { Some(a) => a.desc.clone(), None => self.find(&id).map(|s| super::app::agent_label(&s.runtime)).unwrap_or("Claude").to_string() };
        self.to = a.map(|a| (id, a));
        self.composer.update(cx, |c, cx| c.set_placeholder(format!("Message {name}"), window, cx));
        cx.notify();
    }
    /// Below the message box, so it never scrolls away: a running agent costs credits.
    pub fn crew_list(&self, id: &str, small: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.crew(id, cx);
        let shells = self.open.get(id).filter(|o| o.closed.is_none()).map(|o| o.chat.read(cx).shells(o.started.elapsed())).unwrap_or_default();
        // one you are looking at stays when it is done, or its last lines would be gone before you read them
        let mut shells: Vec<_> = shells.into_iter().map(|x| (x, true)).collect();
        if let Some(p) = self.peek.as_ref().filter(|p| p.id == id && !shells.iter().any(|x| x.0.id == p.shell.id)) { shells.push((p.shell.clone(), false)); }
        if all.is_empty() && shells.is_empty() { return None; }
        let busy = self.crewing.as_deref() == Some(id);
        let to = self.agent_on.as_ref().filter(|s| s.id == id).map(|s| s.tool.clone());
        let n = all.len();
        let sum = all.iter().map(|a| a.tokens).sum::<u64>();
        let stop = |k: SharedString, word: &str| div().id(k).flex_none().px(px(7.)).h(px(22.)).flex().items_center().rounded(px(4.)).label(px(13.)).text_color(theme::t3()).map(|d| if busy { d.opacity(0.5) } else { d.cursor_pointer().hover(|s| s.bg(theme::plate3()).text_color(theme::danger())) }).child(theme::up(word));
        let id = id.to_string();
        let head = (n > 1).then(|| {
            let id = id.clone();
            div().flex().items_center().gap(px(10.)).h(px(28.)).pl(px(10.)).pr(px(4.)).child(div().label(px(14.)).text_color(theme::t2()).child(theme::up(&format!("{n} agents running"))))
                .child(div().flex_1().text_size(px(13.)).text_color(theme::t4()).child(format!("{} tokens", short(sum))))
                .child(stop("stop-all".into(), "Stop all").on_click(cx.listener(move |t, _, window, cx| t.crew_do(id.clone(), None, Do::Stop, window, cx))))
        });
        let main = (n > 0).then(|| div().id("crew-main").flex_none().h(px(32.)).px(px(10.)).flex().items_center().gap(px(9.)).rounded(px(5.)).cursor_pointer().when(to.is_none(), |d| d.bg(theme::plate2())).hover(|s| s.bg(theme::plate2()))
            .child(svg().path("ui/diao.svg").size(px(9.)).flex_none().text_color(theme::t3())).child(div().text_size(px(15.)).text_color(theme::t1()).child("Main chat"))
            .on_click(cx.listener(|t, _, window, cx| t.see_main(window, cx))).into_any_element());
        let list = all.into_iter().enumerate().map(|(i, a)| {
            let (on, a1, tool, id) = (to.as_deref() == Some(&a.tool), a.clone(), a.tool.clone(), id.clone());
            div().id(("crew", i)).flex_none().h(px(32.)).pl(px(10.)).pr(px(4.)).flex().items_center().gap(px(9.)).rounded(px(5.)).cursor_pointer().when(on, |d| d.bg(theme::plate2())).hover(|s| s.bg(theme::plate2()))
                .child(svg().path("ui/dia.svg").size(px(9.)).flex_none().text_color(theme::accent()).with_animation(("crew-beat", i), Animation::new(Duration::from_millis(1200)).repeat().with_easing(pulsating_between(0.35, 1.)), |v, t| v.opacity(t)))
                .children((!small).then(|| div().flex_none().label(px(13.)).text_color(theme::t3()).child(theme::up(&a.kind))))
                .child(div().min_w_0().truncate().text_size(px(15.)).text_color(theme::t1()).child(a.desc.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::t4()).children((!small).then(|| a.now.clone())))
                .child(div().flex_none().text_size(px(13.)).text_color(theme::t3()).child(if a.tokens > 0 { format!("{} | {}{}", time(a.secs), short(a.tokens), if small { "" } else { " tokens" }) } else { time(a.secs) }))
                .child(stop(format!("stop {}", a.tool).into(), "Stop").on_click(cx.listener(move |t, _, window, cx| { cx.stop_propagation(); t.crew_do(id.clone(), Some(a1.clone()), Do::Stop, window, cx) })))
                .on_click(cx.listener(move |t, _, window, cx| t.see(&tool, window, cx))).into_any_element()
        });
        // what Claude Code calls "1 shell still running"; a click shows what it prints
        let list = list.collect::<Vec<_>>().into_iter().chain(shells.into_iter().enumerate().flat_map(|(i, (x, live))| {
            let under = self.peek_box(&id, &x.id);
            let (sid, file, x1) = (id.clone(), x.file.clone(), x.clone());
            let seen = self.peek.as_ref().is_some_and(|p| p.open && p.id == id && p.shell.id == x.id);
            let (talk, path) = (self.open.get(&id).map(|o| o.chat.clone()), x.file.clone());
            let dia = svg().path("ui/dia.svg").size(px(9.)).flex_none();
            let row = div().id(("shell", i)).flex_none().h(px(32.)).px(px(10.)).flex().items_center().gap(px(9.)).rounded(px(5.)).when(seen, |d| d.bg(theme::plate2()))
                .child(if live { dia.text_color(theme::accent()).with_animation(("shell-beat", i), Animation::new(Duration::from_millis(1200)).repeat().with_easing(pulsating_between(0.35, 1.)), |v, t| v.opacity(t)).into_any_element() } else { dia.text_color(theme::t4()).into_any_element() })
                .child(div().flex_none().label(px(13.)).text_color(theme::t3()).child(theme::up("Shell")))
                .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).text_color(theme::t1()).child(x.what.split_whitespace().collect::<Vec<_>>().join(" ")))
                .child(div().flex_none().text_size(px(13.)).text_color(theme::t3()).child(if seen { self.peek_says(live) } else if live { "Still running".into() } else { "Finished".into() }))
                .when(!file.is_empty(), |d| d.cursor_pointer().hover(|s| s.bg(theme::plate2()))
                    .child(svg().path("ui/chev.svg").size(px(11.)).flex_none().text_color(theme::t4()).with_transformation(Transformation::rotate(percentage(if seen { 0. } else { 0.75 }))))
                    .on_click(cx.listener(move |t, _, window, cx| t.peek_at(sid.clone(), x1.clone(), window, cx))))
                .context_menu(move |m, _, _| {
                    let Some(talk) = talk.clone().filter(|_| !path.is_empty()) else { return m };
                    super::files::path_menu(m, path.clone(), move |d, p, cx| talk.update(cx, |_, cx| cx.emit(super::chat::ChatEvent::Act(d, p))))
                }).into_any_element();
            [Some(row), under].into_iter().flatten()
        }));
        Some(div().flex_none().px(px(24.)).pb(px(12.)).mt(px(-8.)).flex().flex_col().children(head).child(div().id("crew").max_h(px(198. + if self.peek.is_some() { self.peek_tall() } else { 0. })).overflow_y_scroll().flex().flex_col().gap(px(1.)).children(main).children(list)).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{rows, same, short, tag, time};
    use core::prelude::v1::test;
    fn lines(s: &str) -> Vec<String> { s.lines().map(String::from).collect() }
    #[test]
    fn reads_claudes_list() {
        let s = lines("❯ count\n● Bash(sleep 55)\n───────────────── Wait one ─\n❯ Message @general-purpose…\n─────────────────────────────\n  enter to view · x to stop\n\n  ○ main\n  ● general-purpose  Sleeping 55 seconds   51s · ↓ 34.2k tokens · 2 queued\n❯ ○ general-purpose  Slow one   stopped · 13s · ↓ 34.2k tokens\n");
        let r = rows(&s);
        assert_eq!(r.len(), 3);
        assert!(!r[0].shown && r[1].shown && !r[1].picked && r[2].picked && r[2].over && !r[1].over);
        assert_eq!(tag(&s).as_deref(), Some("Wait one"));
        let plain = lines("● main idea\n──────────\n❯ \n──────────\n  auto mode on · ↓ to manage");
        assert!(rows(&plain).is_empty() && tag(&plain).is_none());
    }
    #[test]
    fn names_and_numbers() {
        assert!(same("Wait one", "Wait  one") && same("Look for unu…", "Look for unused code") && !same("Wait one", "Wait one more") && !same("…", "x"));
        assert_eq!((short(950), short(34_200), short(1_250_000)), ("950".into(), "34k".into(), "1.2M".into()));
        assert_eq!((time(9), time(75), time(3700)), ("9s".into(), "1m 15s".into(), "1h 01m".into()));
    }
}
