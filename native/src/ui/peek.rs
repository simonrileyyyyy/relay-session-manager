//! A command Claude left running: a click on its row opens a small terminal under it that shows what it prints, as it
//! prints it. Only for looking: nothing you type there reaches the command.
use super::app::Relay;
use super::chat::Shell;
use super::terminal::{TermEvent, TermView};
use super::theme;
use gpui::prelude::*;
use gpui::{div, px, Animation, AnimationExt as _, AnyElement, Context, Entity, Pixels, Subscription, Window};
use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

/// Of a long output only the end is shown.
const LAST: u64 = 512 * 1024;
const LEN: Duration = Duration::from_millis(220);

pub struct Peek {
    /// the session
    pub id: String,
    pub shell: Shell,
    pub term: Entity<TermView>,
    pub open: bool,
    /// how far into the file it is shown
    read: u64,
    reading: bool,
    /// the height it moves away from, and since when
    from: f32,
    at: Instant,
    turn: u32,
    _sub: Subscription,
}
impl Peek {
    fn height(&self, tall: f32) -> f32 {
        let t = gpui::ease_out_quint()((self.at.elapsed().as_secs_f32() / LEN.as_secs_f32()).min(1.));
        self.from + (if self.open { tall } else { 0. } - self.from) * t
    }
}

/// What came after byte `from`, and where the next look starts. True: the file began again.
fn more(file: &str, from: u64) -> Option<(Vec<u8>, u64, bool)> {
    let mut f = std::fs::File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    let again = len < from;
    let mut at = if again { 0 } else { from };
    if len == at { return again.then(|| (vec![], 0, true)); }
    let cut = len - at > LAST;
    if cut { at = len - LAST; }
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut v = vec![];
    f.take(LAST).read_to_end(&mut v).ok()?;
    let next = at + v.len() as u64;
    // not from the middle of a line
    if cut { if let Some(i) = v.iter().position(|b| *b == b'\n') { v.drain(..=i); } }
    Some((v, next, again))
}
/// A file ends its lines with a line feed only; a terminal also has to be told to go back to the left.
fn lines(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() + v.len() / 32);
    for b in v { if *b == b'\n' { out.push(b'\r'); } out.push(*b); }
    out
}
/// The command itself, the way it stands in a terminal.
fn head(what: &str) -> Vec<u8> {
    let all: Vec<String> = what.trim().lines().map(|l| l.chars().filter(|c| !c.is_control()).collect()).collect();
    let more = if all.len() > 4 { " …" } else { "" };
    format!("\x1b[90m$ {}{more}\x1b[0m\r\n", all[..all.len().min(4)].join("\r\n  ")).into_bytes()
}

impl Relay {
    pub fn peek_tall(&self) -> f32 { (f32::from(self.win_h) * 0.3).clamp(120., 260.) }
    /// Opens the output under the row of `x`, or closes it.
    pub fn peek_at(&mut self, id: String, x: Shell, window: &mut Window, cx: &mut Context<Self>) {
        let tall = self.peek_tall();
        if self.peek.as_ref().is_some_and(|p| p.id == id && p.shell.id == x.id) { return self.peek_turn(None, window, cx); }
        let from = self.peek.as_ref().map_or(0., |p| p.height(tall));
        let dir = self.find(&id).map(|s| s.dir).unwrap_or_default();
        let term = cx.new(|cx| {
            let mut t = TermView::new(format!("peek:{}", x.id), cx);
            (t.closed, t.dir) = (true, dir);
            t.print(&head(&x.what), cx);
            t
        });
        let _sub = cx.subscribe_in(&term, window, |t, _, e: &TermEvent, window, cx| t.on_term(e, window, cx));
        let turn = self.peek.as_ref().map_or(0, |p| p.turn + 1);
        self.peek = Some(Peek { id, shell: x, term, open: true, read: 0, reading: false, from, at: Instant::now(), turn, _sub });
        self.peek_more(cx);
        cx.notify();
    }
    /// Opens or closes the one that is there; `None`: the other way round.
    pub fn peek_turn(&mut self, open: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let tall = self.peek_tall();
        let Some(p) = &mut self.peek else { return };
        let open = open.unwrap_or(!p.open);
        if open == p.open { return; }
        p.from = p.height(tall);
        (p.open, p.at, p.turn) = (open, Instant::now(), p.turn + 1);
        let turn = p.turn;
        if !open {
            if p.term.read(cx).focus.is_focused(window) { self.composer.update(cx, |c, cx| c.focus(window, cx)); }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LEN).await;
                let _ = this.update(cx, |t, cx| if t.peek.as_ref().is_some_and(|p| p.turn == turn && !p.open) { t.peek = None; cx.notify(); });
            }).detach();
        }
        cx.notify();
    }
    /// Looks whether the command has printed more.
    pub fn peek_more(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.peek.as_mut().filter(|p| p.open && !p.reading) else { return };
        p.reading = true;
        let (file, from, term) = (p.shell.file.clone(), p.read, p.term.clone());
        cx.spawn(async move |this, cx| {
            let got = cx.background_executor().spawn(async move { more(&file, from).map(|(v, n, again)| (lines(&v), n, again)) }).await;
            let _ = this.update(cx, |t, cx| {
                // another one may be open by now
                let Some(p) = t.peek.as_mut().filter(|p| p.term == term) else { return };
                p.reading = false;
                let Some((v, next, again)) = got else { return };
                p.read = next;
                let top = head(&p.shell.what);
                term.update(cx, |t, cx| { if again { t.print(b"\x1bc", cx); t.print(&top, cx); } t.print(&v, cx) });
            });
        }).detach();
    }
    /// What the row says on its right while the output is open.
    pub fn peek_says(&self, live: bool) -> String {
        let Some(p) = &self.peek else { return String::new() };
        let secs = (chrono::Utc::now().timestamp_millis() - p.shell.since).max(0) as u64 / 1000;
        match (live, p.read > 0) {
            (true, true) => format!("Running {}", super::crew::time(secs)),
            (true, false) => format!("No output yet | {}", super::crew::time(secs)),
            (false, true) => "Finished".into(),
            (false, false) => "Finished without output".into(),
        }
    }
    pub fn peek_box(&self, id: &str, shell: &str) -> Option<AnyElement> {
        let p = self.peek.as_ref().filter(|p| p.id == id && p.shell.id == shell)?;
        let tall = self.peek_tall();
        let (from, to) = (p.from, if p.open { tall } else { 0. });
        let inner = div().absolute().top(px(4.)).left_0().right_0().h(px(tall - 4.)).rounded(px(6.)).border_1().border_color(theme::line()).overflow_hidden().child(p.term.clone());
        let h = |v: f32| -> Pixels { px(v.max(0.)) };
        Some(div().flex_none().relative().w_full().overflow_hidden().child(inner)
            .with_animation(("peek", p.turn as usize), Animation::new(LEN).with_easing(gpui::ease_out_quint()), move |d, t| d.h(h(from + (to - from) * t))).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{head, lines, more, LAST};
    use core::prelude::v1::test;
    #[test]
    fn follows_a_file() {
        let p = std::env::temp_dir().join(format!("relay-peek-{}.output", std::process::id()));
        let f = p.to_str().unwrap();
        assert!(more(f, 0).is_none());
        std::fs::write(&p, "one\n").unwrap();
        assert_eq!(more(f, 0), Some((b"one\n".to_vec(), 4, false)));
        assert_eq!(more(f, 4), None);
        std::fs::write(&p, "one\ntwo").unwrap();
        assert_eq!(more(f, 4), Some((b"two".to_vec(), 7, false)));
        // began again
        std::fs::write(&p, "x").unwrap();
        assert_eq!(more(f, 7), Some((b"x".to_vec(), 1, true)));
        std::fs::write(&p, "").unwrap();
        assert_eq!(more(f, 1), Some((vec![], 0, true)));
        // a long one: whole lines from its end
        std::fs::write(&p, "0123456\n".repeat(LAST as usize / 8 + 50) + "end").unwrap();
        let (v, next, _) = more(f, 0).unwrap();
        assert!(v.starts_with(b"0123456\n") && v.ends_with(b"\nend") && v.len() < LAST as usize && next == std::fs::metadata(&p).unwrap().len());
        std::fs::remove_file(&p).unwrap();
    }
    #[test]
    fn looks_like_a_terminal() {
        assert_eq!(lines(b"a\nb"), b"a\r\nb");
        assert_eq!(head("npm run dev\n"), b"\x1b[90m$ npm run dev\x1b[0m\r\n");
        assert_eq!(head("a\nb\x1b[2J"), b"\x1b[90m$ a\r\n  b[2J\x1b[0m\r\n");
        assert!(head("1\n2\n3\n4\n5").ends_with("4 …\x1b[0m\r\n".as_bytes()));
    }
}
