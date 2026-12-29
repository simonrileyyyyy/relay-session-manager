// One session's terminal: Alacritty's engine holds the screen and the scrollback, this file
// draws it and turns keys and the mouse into what the program expects.
use super::files::{path_menu, PathDo};
use super::{backend, theme};
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use gpui::*;
use super::menu::{ContextMenuExt as _, PopupMenuItem};
use parking_lot::Mutex;
use serde_json::json;
use std::ops::Range;
use std::sync::Arc;

pub const FONT_SIZE: f32 = 13.;
const LINE: f32 = 1.35;
const PAD: f32 = 10.;

#[derive(Clone, Default)]
pub struct Proxy(Arc<Mutex<Vec<Event>>>);
impl EventListener for Proxy {
    fn send_event(&self, e: Event) {
        self.0.lock().push(e);
    }
}

#[derive(Clone, Copy)]
struct Dim(usize, usize);
impl Dimensions for Dim {
    fn total_lines(&self) -> usize { self.1 }
    fn screen_lines(&self) -> usize { self.1 }
    fn columns(&self) -> usize { self.0 }
}

pub struct TermView {
    pub id: String,
    term: Term<Proxy>,
    parser: Processor,
    events: Proxy,
    pub focus: FocusHandle,
    size: (usize, usize),
    cell: Size<Pixels>,
    origin: Point<Pixels>,
    dragging: bool,
    /// the link under the mouse: row on screen, columns, text
    link: Option<(usize, usize, usize, String)>,
    /// the rows the mouse was on last, and the real paths in them
    paths: ([String; 3], Vec<(usize, usize, String)>),
    scroll_rest: f32,
    marked: Option<String>,
    /// the program is attached and wants to know the size
    pub ready: bool,
    pub closed: bool,
    pub got_output: bool,
    pub claude: bool,
    /// the session's folder
    pub dir: String,
    /// what was pasted here last: Claude's box only shows labels for long texts
    pub pastes: Vec<String>,
    /// goes up with every piece of output
    pub rev: u64,
}

pub enum TermEvent { Pasted, Link(String), Act(PathDo, String) }

/// The address or path under column `col` of a row with one character per column: (from, to, text).
pub fn link_at(row: &[char], col: usize) -> Option<(usize, usize, String)> {
    use once_cell::sync::Lazy;
    use regex::Regex;
    static LINK: Lazy<Regex> = Lazy::new(|| Regex::new(concat!(
        r#"\[Image #\d+\]|https?://[^\s"'<>`│]+"#,
        r#"|"(?:[A-Za-z]:[\\/]|~?[\\/]|\.{1,2}[\\/])[^"<>|*?│]+""#, // quoted: may hold spaces
        r#"|(?:[A-Za-z]:[\\/]|~[\\/]|\.{1,2}[\\/]|[\w@.-]+[\\/])[^\s"'<>|`*?()│]*"#,
        r#"|[\w-][\w.-]*\.[A-Za-z][A-Za-z0-9]{0,5}(?::\d+)?"#,
    )).unwrap());
    let text: String = row.iter().collect();
    LINK.find_iter(&text).find_map(|m| {
        let from = text[..m.start()].chars().count();
        let quoted = m.as_str().starts_with('"');
        let t = if quoted { m.as_str().trim_matches('"') } else if m.as_str().starts_with('[') { m.as_str() } else { m.as_str().trim_end_matches(['.', ',', ';', ':', '!', ')', ']', '…']) };
        let from = from + quoted as usize;
        let to = from + t.chars().count();
        ((from..to).contains(&col) && t.chars().any(char::is_alphabetic)).then(|| (from, to, t.to_string()))
    })
}
impl EventEmitter<TermEvent> for TermView {}
impl Focusable for TermView {
    fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() }
}

fn ansi(i: usize) -> Rgb {
    const C: [u32; 16] = [
        0x30302e, 0xe5707a, 0x8fc27a, 0xe2b55f, 0x7fa8dc, 0xc39ad6, 0x7cc0bd, 0xc2c0b6,
        0x75736b, 0xf08b93, 0xa9d696, 0xf0c97a, 0x9dc0ec, 0xd6b4e6, 0x9ad6d2, 0xfaf9f5,
    ];
    // darker, for the light looks
    const L: [u32; 16] = [
        0x2b2d31, 0xb3261e, 0x2f7d32, 0x8a5a00, 0x1f5fae, 0x8a3fa8, 0x0f7472, 0x6b6e73,
        0x5c5f65, 0xc62f26, 0x2a8a3a, 0x9a6700, 0x2a6fc4, 0x9b4bbb, 0x12827f, 0x16181c,
    ];
    let v = match i {
        0..=15 => if theme::is_light() { L[i] } else { C[i] },
        16..=231 => {
            let n = i - 16;
            let f = |x: usize| if x == 0 { 0 } else { 55 + x as u32 * 40 };
            (f(n / 36) << 16) | (f(n / 6 % 6) << 8) | f(n % 6)
        }
        _ => { let g = 8 + (i.min(255) as u32 - 232) * 10; (g << 16) | (g << 8) | g }
    };
    Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 }
}
fn rgb_of(h: Hsla) -> Rgb { let c = h.to_rgb(); let f = |v: f32| (v * 255.).round() as u8; Rgb { r: f(c.r), g: f(c.g), b: f(c.b) } }
fn front() -> Rgb { if theme::is_light() { Rgb { r: 0x24, g: 0x26, b: 0x2a } } else { Rgb { r: 0xe4, g: 0xe5, b: 0xe0 } } }
fn back() -> Rgb { rgb_of(theme::void()) }
/// Programs pick colours for a dark screen: on a light one, pale text is darkened until it can be read.
fn readable(c: Rgb) -> Rgb {
    let l = (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32) / 255.;
    if l < 0.5 { return c; }
    let k = 0.38 / l;
    let f = |v: u8| (v as f32 * k) as u8;
    Rgb { r: f(c.r), g: f(c.g), b: f(c.b) }
}

fn color(c: Color, custom: &alacritty_terminal::term::color::Colors) -> Rgb {
    let at = |i: usize| custom[i];
    match c {
        Color::Spec(r) => r,
        Color::Indexed(i) => at(i as usize).unwrap_or_else(|| ansi(i as usize)),
        Color::Named(n) => {
            let i = n as usize;
            if let Some(r) = at(i) { return r; }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::DimForeground => front(),
                NamedColor::Background => back(),
                NamedColor::Cursor => Rgb { r: 0xb4, g: 0xf0, b: 0x2a },
                _ if i < 16 => ansi(i),
                _ => ansi(i.saturating_sub(NamedColor::DimBlack as usize).min(7)),
            }
        }
    }
}
fn hue(c: Rgb) -> Hsla { rgb(((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32).into() }

/// A stretch of cells that look the same, drawn as one shaped piece of text.
struct Piece { row: usize, col: usize, text: String, fg: Hsla, bold: bool, italic: bool, underline: bool, strike: bool }
struct Fill { row: usize, col: usize, len: usize, color: Hsla }
struct Frame { pieces: Vec<Piece>, fills: Vec<Fill>, cursor: Option<(usize, usize, CursorShape)> }

/// The lines of a message box `cols` wide as they were written: where Claude broke a line because it was full, there is no line break.
/// Each line comes with the width it takes.
fn unwrapped(lines: &[(String, usize)], cols: usize) -> String {
    let full = cols.saturating_sub(3);
    let mut out = String::new();
    for (i, (l, _)) in lines.iter().enumerate() {
        if i > 0 {
            let (last, w) = &lines[i - 1];
            let next = l.split(' ').next().unwrap_or("").chars().count();
            let word = last.rsplit(' ').next().unwrap_or("").chars().count();
            if last.is_empty() || next == 0 || w + 1 + next < full { out.push('\n'); }
            // one word longer than a line was cut, not broken at a space
            else if *w + 1 < full || word + next <= full { out.push(' '); }
        }
        out.push_str(l);
    }
    out
}

impl TermView {
    pub fn new(id: String, cx: &mut Context<Self>) -> Self {
        let events = Proxy::default();
        let size = (100, 30);
        let term = Term::new(Config { scrolling_history: 10_000, ..Config::default() }, &Dim(size.0, size.1), events.clone());
        Self {
            id, term, events, parser: Processor::new(), focus: cx.focus_handle(), size,
            cell: Size { width: px(8.), height: px(18.) }, origin: Point::default(), dragging: false, link: None, paths: Default::default(), scroll_rest: 0.,
            marked: None, ready: false, closed: false, got_output: false, claude: false, dir: String::new(), pastes: vec![], rev: 0,
        }
    }

    /// Output from before, at the size it was made for. What it asks has been answered then.
    pub fn replay(&mut self, data: &str, cols: usize, rows: usize, cx: &mut Context<Self>) {
        // it stays at that size until it is drawn: smaller and larger again would bring old lines back
        if cols > 1 && rows > 1 { self.size = (cols, rows); self.term.resize(Dim(cols, rows)); }
        self.got_output = true;
        self.rev += 1;
        self.parser.advance(&mut self.term, data.as_bytes());
        self.events.0.lock().clear();
        cx.notify();
    }
    /// Text that only stands here to be read: whatever it asks of a terminal goes nowhere.
    pub fn print(&mut self, data: &[u8], cx: &mut Context<Self>) {
        self.rev += 1;
        self.parser.advance(&mut self.term, data);
        self.events.0.lock().clear();
        cx.notify();
    }
    pub fn feed(&mut self, data: &str, cx: &mut Context<Self>) {
        self.got_output = true;
        self.rev += 1;
        self.parser.advance(&mut self.term, data.as_bytes());
        let evs = std::mem::take(&mut *self.events.0.lock());
        for e in evs {
            match e {
                Event::PtyWrite(s) => self.send(&s),
                Event::ClipboardStore(_, s) => cx.write_to_clipboard(ClipboardItem::new_string(s)),
                // Reading the clipboard is refused on purpose: a program could take what you last copied.
                Event::ColorRequest(i, f) => { let c = color(if i < 256 { Color::Indexed(i as u8) } else if i == 257 { Color::Named(NamedColor::Background) } else { Color::Named(NamedColor::Foreground) }, self.term.colors()); self.send(&f(c)); }
                _ => {}
            }
        }
        cx.notify();
    }

    pub fn send(&self, data: &str) {
        if !self.closed { backend::send("terminal-input", vec![json!(self.id), json!(data)]); }
    }
    pub fn attach(&mut self, cx: &mut Context<Self>) {
        self.ready = true;
        backend::send("terminal-resize", vec![json!(self.id), json!(self.size.0), json!(self.size.1)]);
        cx.notify();
    }

    /// The visible screen's rows as plain text (always the newest, wherever you scrolled).
    pub fn screen(&self) -> Vec<String> { self.rows(0) }
    /// What is written in Claude's own message box and not sent yet; `None` when there is no box to read.
    pub fn draft(&self) -> Option<String> {
        let g = self.term.grid();
        let all = self.rows(0);
        let rules: Vec<usize> = (0..all.len()).filter(|i| super::app::is_rule(&all[*i])).collect();
        let [.., top, end] = rules[..] else { return None };
        let bash = all.get(top + 1)?.starts_with('!');
        if end < top + 2 || !(bash || all[top + 1].starts_with('❯')) { return None; }
        let cursor = g.cursor.point;
        let (mut lines, mut faint, mut solid) = (vec![], false, false);
        for l in top + 1..end {
            let row = &g[Line(l as i32)];
            let (mut s, mut w) = (String::new(), 0);
            for c in 2..g.columns() {
                let cell = &row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
                // the hint in an empty box, and what Claude suggests behind your text, are faint
                if cell.flags.contains(Flags::DIM) { faint |= cell.c != ' '; continue; }
                let here = cursor.line.0 == l as i32 && cursor.column.0 == c || cell.flags.contains(Flags::INVERSE);
                if cell.c != ' ' { if !here { solid = true; } w = c - 1; s.push(cell.c); s.extend(cell.zerowidth().into_iter().flatten()); }
                else { s.push(' '); }
            }
            // a space you typed last shows only by where the cursor is
            let kept = s.trim_end().len();
            let gap = if l + 1 == end && cursor.line.0 == l as i32 { cursor.column.0.saturating_sub(2 + w) } else { 0 };
            s.truncate(kept);
            if kept > 0 { s.push_str(&" ".repeat(gap.min(1))); }
            lines.push((s, w));
        }
        if faint && !solid { lines.clear(); }
        Some(format!("{}{}", if bash { "!" } else { "" }, unwrapped(&lines, g.columns())))
    }
    /// The screen plus `extra` rows of the scrollback above it.
    pub fn rows(&self, extra: usize) -> Vec<String> {
        let g = self.term.grid();
        let top = -(extra.min(g.history_size()) as i32);
        (top..g.screen_lines() as i32).map(|l| {
            let row = &g[Line(l)];
            let mut s = String::with_capacity(g.columns());
            for c in 0..g.columns() {
                let cell = &row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
                s.push(cell.c);
            }
            s.truncate(s.trim_end().len());
            s
        }).collect()
    }
    /// The screen with its looks, for reading Claude's panels; `back` adds rows above it.
    pub fn styled(&self, back: usize) -> super::panel::Screen {
        let g = self.term.grid();
        let back = back.min(g.history_size());
        let lines = (-(back as i32)..g.screen_lines() as i32).map(|l| {
            let row = &g[Line(l)];
            let mut runs: Vec<super::panel::Run> = vec![];
            for c in 0..g.columns() {
                let cell = &row[Column(c)];
                if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
                let hex = |c: Color| { let c = color(c, self.term.colors()); format!("{:02x}{:02x}{:02x}", c.r, c.g, c.b) };
                let mut f = String::new();
                if cell.flags.contains(Flags::INVERSE) { f.push('i'); }
                if cell.flags.contains(Flags::BOLD) { f.push('b'); }
                if cell.flags.contains(Flags::DIM) { f.push('d'); }
                if cell.bg != Color::Named(NamedColor::Background) { f.push('B'); f.push_str(&hex(cell.bg)); }
                if cell.fg != Color::Named(NamedColor::Foreground) { f.push('f'); f.push_str(&hex(cell.fg)); }
                match runs.last_mut() { Some(r) if r.1 == f => r.0.push(cell.c), _ => runs.push((cell.c.to_string(), f)) }
            }
            runs
        }).collect();
        super::panel::Screen { lines, cols: g.columns(), cy: self.cursor_row() + back, hidden: !self.term.mode().contains(TermMode::SHOW_CURSOR) }
    }
    pub fn cursor_row(&self) -> usize { self.term.grid().cursor.point.line.0.max(0) as usize }
    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) { self.term.scroll_display(Scroll::Bottom); cx.notify(); }
    pub fn selected(&self) -> Option<String> { self.term.selection_to_string().filter(|s| !s.is_empty()) }

    pub fn paste(&mut self, text: &str) {
        if text.len() > 300 || text.contains('\n') { if self.pastes.len() >= 20 { self.pastes.remove(0); } self.pastes.push(text.into()); }
        let t = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            // the end marker inside pasted text would let it break out of the paste
            self.send(&format!("\x1b[200~{}\x1b[201~", t.replace("\x1b[201~", "")));
        } else { self.send(&t); }
    }
    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = super::pasted::clipboard(cx) else { return };
        if let Some(t) = item.text().filter(|t| !t.is_empty()) { self.paste(&t); }
        else if item.entries().iter().any(|e| matches!(e, ClipboardEntry::Image(_))) {
            self.send("\x1bv"); // Claude Code's key for attaching the clipboard's picture
            cx.emit(TermEvent::Pasted);
        }
    }

    fn fit(&mut self, b: Bounds<Pixels>, cell: Size<Pixels>) {
        self.cell = cell;
        self.origin = b.origin + point(px(PAD), px(PAD));
        let cols = (((b.size.width - px(PAD * 2.)) / cell.width).floor() as usize).max(20);
        let rows = (((b.size.height - px(PAD * 1.5)) / cell.height).floor() as usize).max(4);
        if (cols, rows) != self.size {
            self.size = (cols, rows);
            self.term.resize(Dim(cols, rows));
            if self.ready && !self.closed { backend::send("terminal-resize", vec![json!(self.id), json!(cols), json!(rows)]); }
        }
    }

    fn frame(&self, focused: bool) -> Frame {
        let c = self.term.renderable_content();
        let off = c.display_offset as i32;
        let (mut pieces, mut fills): (Vec<Piece>, Vec<Fill>) = (Vec::with_capacity(self.size.1 * 3), vec![]);
        let mut open: Option<Piece> = None;
        let mut next_col = 0;
        let (light, paper) = (theme::is_light(), back());
        for it in c.display_iter {
            let (row, col, f) = ((it.point.line.0 + off) as usize, it.point.column.0, it.cell.flags);
            if f.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
            let wide = f.contains(Flags::WIDE_CHAR);
            let (mut fg, mut bg) = (color(it.cell.fg, c.colors), color(it.cell.bg, c.colors));
            if f.contains(Flags::BOLD) { if let Color::Named(n) = it.cell.fg { if (n as usize) < 8 { fg = ansi(n as usize + 8); } } }
            if f.contains(Flags::INVERSE) { std::mem::swap(&mut fg, &mut bg); }
            let w = if wide { 2 } else { 1 };
            if light && bg == paper { fg = readable(fg); }
            if bg != paper { push_fill(&mut fills, row, col, w, hue(bg)); }
            if c.selection.is_some_and(|s| s.contains(it.point)) { push_fill(&mut fills, row, col, w, if light { hsla(0.6, 0.6, 0.5, 0.25) } else { hsla(0., 0., 1., 0.18) }); }
            let blank = it.cell.c == ' ' && !f.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
            if blank || f.contains(Flags::HIDDEN) || it.cell.c == '\t' { pieces.extend(open.take()); continue; }
            let mut color = hue(fg);
            if f.contains(Flags::DIM) { color.a = 0.6; }
            let (bold, italic, underline, strike) = (f.contains(Flags::BOLD), f.contains(Flags::ITALIC), f.intersects(Flags::ALL_UNDERLINES), f.contains(Flags::STRIKEOUT));
            // plain ASCII runs together; anything else gets its own place, so a fallback font's
            // width can never push the rest of the line out of its columns
            let solo = !it.cell.c.is_ascii() || wide || it.cell.zerowidth().is_some();
            let joins = !solo && open.as_ref().is_some_and(|p| p.row == row && next_col == col && p.fg == color && p.bold == bold && p.italic == italic && p.underline == underline && p.strike == strike);
            if joins { if let Some(p) = open.as_mut() { p.text.push(it.cell.c); } }
            else {
                pieces.extend(open.take());
                let mut text = String::from(it.cell.c);
                if let Some(z) = it.cell.zerowidth() { text.extend(z); }
                let p = Piece { row, col, text, fg: color, bold, italic, underline, strike };
                if solo { pieces.push(p); } else { open = Some(p); }
            }
            next_col = col + 1;
        }
        pieces.extend(open);
        let cur = c.cursor;
        let row = cur.point.line.0 + off;
        let cursor = (cur.shape != CursorShape::Hidden && row >= 0 && (row as usize) < self.size.1 && !self.closed)
            .then(|| (row as usize, cur.point.column.0, if focused { cur.shape } else { CursorShape::HollowBlock }));
        Frame { pieces, fills, cursor }
    }

    fn at(&self, p: Point<Pixels>) -> (GridPoint, Side) {
        let x = ((p.x - self.origin.x) / self.cell.width).max(0.);
        let y = ((p.y - self.origin.y) / self.cell.height).max(0.);
        let col = (x as usize).min(self.size.0 - 1);
        let row = (y as usize).min(self.size.1 - 1) as i32 - self.term.grid().display_offset() as i32;
        (GridPoint::new(Line(row), Column(col)), if x.fract() > 0.5 { Side::Right } else { Side::Left })
    }
    fn wants_mouse(&self, m: &Modifiers) -> bool { self.term.mode().intersects(TermMode::MOUSE_MODE) && !m.shift }
    fn report(&self, button: u8, p: Point<Pixels>, down: bool) {
        let (g, _) = self.at(p);
        let row = g.line.0 + self.term.grid().display_offset() as i32 + 1;
        if self.term.mode().contains(TermMode::SGR_MOUSE) {
            self.send(&format!("\x1b[<{button};{};{row}{}", g.column.0 + 1, if down { 'M' } else { 'm' }));
        }
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        if self.wants_mouse(&e.modifiers) { self.report(0, e.position, true); return; }
        let (p, side) = self.at(e.position);
        let ty = match e.click_count { 1 => SelectionType::Simple, 2 => SelectionType::Semantic, _ => SelectionType::Lines };
        self.term.selection = Some(Selection::new(ty, p, side));
        self.dragging = true;
        cx.notify();
    }
    fn mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.dragging || e.pressed_button != Some(MouseButton::Left) {
            let (p, _) = self.at(e.position);
            let g = self.term.grid();
            let row = |l: i32| -> String { if l < -(g.history_size() as i32) || l >= self.size.1 as i32 { return String::new(); } (0..self.size.0).map(|c| g[Line(l)][Column(c)].c).collect() };
            let rows = [-1, 0, 1].map(|d| row(p.line.0 + d));
            let chars: Vec<char> = rows[1].chars().collect();
            // a word with an address behind it, as Claude writes its links
            let (line, on) = (Line(p.line.0), g[Line(p.line.0)][Column(p.column.0)].hyperlink());
            let hidden = on.and_then(|h| {
                let to = super::links::behind(h.uri())?;
                let same = |c: &usize| g[line][Column(*c)].hyperlink().as_ref() == Some(&h);
                let from = (0..p.column.0).rev().take_while(same).last().unwrap_or(p.column.0);
                Some((from, (p.column.0..self.size.0).take_while(same).last().unwrap_or(p.column.0) + 1, to))
            });
            if self.paths.0 != rows {
                let mut l = super::links::in_rows([&rows[0], &rows[1], &rows[2]], self.size.0);
                l.extend(super::links::names_in(&rows[1], &self.dir));
                self.paths = (rows.clone(), l);
            }
            let at = (p.line.0 + self.term.grid().display_offset() as i32) as usize;
            let new = hidden.or_else(|| self.paths.1.iter().find(|l| (l.0..l.1).contains(&p.column.0)).cloned()).or_else(|| link_at(&chars, p.column.0)).map(|(a, b, t)| (at, a, b, t));
            if new != self.link { self.link = new; cx.notify(); }
            return;
        }
        // dragging past an edge scrolls
        if e.position.y < self.origin.y { self.term.scroll_display(Scroll::Delta(1)); }
        else if e.position.y > self.origin.y + self.cell.height * self.size.1 as f32 { self.term.scroll_display(Scroll::Delta(-1)); }
        let (p, side) = self.at(e.position);
        if let Some(s) = self.term.selection.as_mut() { s.update(p, side); }
        cx.notify();
    }
    fn mouse_up(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.wants_mouse(&e.modifiers) && !self.dragging { self.report(0, e.position, false); }
        self.dragging = false;
        if self.term.selection.as_ref().is_some_and(|s| s.is_empty()) {
            self.term.selection = None;
            // a plain click, not a selection
            if let Some((_, _, _, t)) = self.link.clone().filter(|_| e.click_count == 1) { cx.emit(TermEvent::Link(t)); }
        }
        cx.notify();
    }
    fn wheel(&mut self, e: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.scroll_rest += e.delta.pixel_delta(self.cell.height).y / self.cell.height;
        let n = self.scroll_rest.trunc() as i32;
        if n == 0 { return; }
        self.scroll_rest -= n as f32;
        if self.wants_mouse(&e.modifiers) {
            for _ in 0..n.abs().min(10) { self.report(if n > 0 { 64 } else { 65 }, e.position, true); }
        } else if self.term.mode().contains(TermMode::ALT_SCREEN) {
            for _ in 0..n.abs().min(10) { self.send(if n > 0 { "\x1b[A" } else { "\x1b[B" }); }
        } else { self.term.scroll_display(Scroll::Delta(n)); }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) { self.press(&e.keystroke, cx); }
    pub fn press(&mut self, e: &Keystroke, cx: &mut Context<Self>) {
        let (k, m) = (e.key.as_str(), e.modifiers);
        // Claude's "send now"; for the others it is a new line
        if self.claude && k == "enter" && m.control && !m.shift && !m.alt { self.typed("\x1b[13;5u", cx); cx.stop_propagation(); return; }
        let cmd = if cfg!(target_os = "macos") { m.platform } else { m.control };
        if !m.alt && ((cmd && k == "v") || (m.shift && !m.control && k == "insert")) { self.paste_clipboard(cx); cx.stop_propagation(); return; }
        if !m.alt && cmd && k == "c" {
            if let Some(t) = self.selected() {
                cx.write_to_clipboard(ClipboardItem::new_string(t));
                self.term.selection = None; cx.notify(); cx.stop_propagation(); return;
            }
            if m.shift || m.platform { cx.stop_propagation(); return; }
        }
        if m.shift && !m.control && (k == "pageup" || k == "pagedown") {
            self.term.scroll_display(if k == "pageup" { Scroll::PageUp } else { Scroll::PageDown });
            cx.notify(); cx.stop_propagation(); return;
        }
        if let Some(s) = key_bytes(k, &m, e.key_char.as_deref(), self.term.mode().contains(TermMode::APP_CURSOR)) {
            self.typed(&s, cx);
            cx.stop_propagation();
        }
        // anything else is text and arrives through replace_text_in_range (which input methods use too)
    }
    fn typed(&mut self, s: &str, cx: &mut Context<Self>) {
        self.term.selection = None;
        self.term.scroll_display(Scroll::Bottom);
        self.send(s);
        cx.notify();
    }
}
fn push_fill(v: &mut Vec<Fill>, row: usize, col: usize, len: usize, color: Hsla) {
    if let Some(l) = v.last_mut() { if l.row == row && l.col + l.len == col && l.color == color { l.len += len; return; } }
    v.push(Fill { row, col, len, color });
}

/// The bytes a special key sends, or None for ordinary text.
pub fn key_bytes(k: &str, m: &Modifiers, ch: Option<&str>, app_cursor: bool) -> Option<String> {
    let modn = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.control as u8;
    let arrow = |c: char| if modn > 1 { format!("\x1b[1;{modn}{c}") } else if app_cursor { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let tilde = |n: u8| if modn > 1 { format!("\x1b[{n};{modn}~") } else { format!("\x1b[{n}~") };
    Some(match k {
        "enter" if m.shift || m.control => "\x1b[13;2u".into(), // a new line in Claude Code, not "send"
        "enter" if m.alt => "\x1b\r".into(),
        "enter" => "\r".into(),
        "escape" => "\x1b".into(),
        "tab" if m.shift => "\x1b[Z".into(),
        "tab" if m.control => return None,
        "tab" => "\t".into(),
        "backspace" if m.control => "\x17".into(),
        "backspace" if m.alt => "\x1b\x7f".into(),
        "backspace" => "\x7f".into(),
        "delete" if m.control => "\x1bd".into(),
        "delete" => tilde(3), "insert" => tilde(2), "pageup" => tilde(5), "pagedown" => tilde(6),
        "up" => arrow('A'), "down" => arrow('B'), "right" => arrow('C'), "left" => arrow('D'), "home" => arrow('H'), "end" => arrow('F'),
        "f1" => "\x1bOP".into(), "f2" => "\x1bOQ".into(), "f3" => "\x1bOR".into(), "f4" => "\x1bOS".into(),
        "f5" => tilde(15), "f6" => tilde(17), "f7" => tilde(18), "f8" => tilde(19), "f9" => tilde(20), "f10" => tilde(21), "f11" => tilde(23), "f12" => tilde(24),
        // AltGr types characters as Ctrl+Alt on Windows: that is text, not a shortcut
        _ if m.control && m.alt && ch.is_some() => return None,
        "space" if m.control => "\0".into(),
        _ if m.control && k.len() == 1 => {
            let c = k.as_bytes()[0].to_ascii_lowercase();
            let b = match c { b'a'..=b'z' => c - 96, b'[' => 27, b'\\' => 28, b']' => 29, b'^' | b'6' => 30, b'_' | b'-' | b'/' => 31, _ => return None };
            (b as char).to_string()
        }
        _ if m.alt && !m.platform && k.chars().count() == 1 => format!("\x1b{}", if m.shift { k.to_uppercase() } else { k.into() }),
        _ => return None,
    })
}

impl EntityInputHandler for TermView {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> { None }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> { Some(UTF16Selection { range: 0..0, reversed: false }) }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> { self.marked.as_ref().map(|m| 0..m.encode_utf16().count()) }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) { self.marked = None; }
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        if !text.is_empty() { self.typed(text, cx); }
    }
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        self.marked = (!text.is_empty()).then(|| text.to_string());
        cx.notify();
    }
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let p = self.term.grid().cursor.point;
        Some(Bounds { origin: self.origin + point(self.cell.width * p.column.0 as f32, self.cell.height * p.line.0.max(0) as f32), size: self.cell })
    }
    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { None }
}

impl Render for TermView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (me, me2, me3) = (cx.entity(), cx.entity(), cx.entity());
        div().id("term").key_context("Terminal").track_focus(&self.focus).size_full().bg(theme::void()).cursor(if self.link.is_some() { CursorStyle::PointingHand } else { CursorStyle::IBeam })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll_wheel(cx.listener(Self::wheel))
            .child(canvas(
                move |b, window, cx| {
                    let font_id = window.text_system().resolve_font(&theme::mono());
                    let w = window.text_system().ch_advance(font_id, px(FONT_SIZE)).unwrap_or(px(8.));
                    let sf = window.scale_factor();
                    // whole device pixels, so box-drawing lines meet and text stays sharp
                    let snap = |v: Pixels| px((f32::from(v) * sf).round() / sf);
                    let cell = Size { width: w, height: snap(px(FONT_SIZE * LINE)) };
                    me.update(cx, |t, _| { t.fit(b, cell); let f = t.focus.is_focused(window); (t.frame(f), t.marked.clone(), t.link.as_ref().map(|l| (l.0, l.1, l.2))) })
                },
                move |b, (frame, marked, link), window, cx| {
                    let (cell, origin, focus) = { let t = me2.read(cx); (t.cell, t.origin, t.focus.clone()) };
                    window.handle_input(&focus, ElementInputHandler::new(b, me2.clone()), cx);
                    let at = |row: usize, col: usize| origin + point(cell.width * col as f32, cell.height * row as f32);
                    for f in &frame.fills {
                        window.paint_quad(fill(Bounds { origin: at(f.row, f.col), size: size(cell.width * f.len as f32, cell.height) }, f.color));
                    }
                    if let Some((row, a, z)) = link { window.paint_quad(fill(Bounds { origin: at(row, a) + point(px(0.), cell.height - px(1.5)), size: size(cell.width * (z - a) as f32, px(1.)) }, theme::accent())); }
                    let mut under = None;
                    if let Some((row, col, shape)) = frame.cursor {
                        let r = Bounds { origin: at(row, col), size: cell };
                        match shape {
                            CursorShape::Beam => window.paint_quad(fill(Bounds { origin: r.origin, size: size(px(2.), cell.height) }, theme::accent())),
                            CursorShape::Underline => window.paint_quad(fill(Bounds { origin: r.origin + point(px(0.), cell.height - px(2.)), size: size(cell.width, px(2.)) }, theme::accent())),
                            CursorShape::HollowBlock => window.paint_quad(outline(r, theme::accent(), BorderStyle::Solid)),
                            _ => { window.paint_quad(fill(r, theme::accent())); under = Some((row, col)); }
                        }
                    }
                    for p in frame.pieces {
                        let covered = under == Some((p.row, p.col)) && p.text.chars().count() == 1;
                        let mut f = theme::mono();
                        if p.bold { f.weight = FontWeight::SEMIBOLD; }
                        if p.italic { f.style = FontStyle::Italic; }
                        let run = TextRun {
                            len: p.text.len(), font: f, color: if covered { theme::void() } else { p.fg }, background_color: None,
                            underline: p.underline.then(|| UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
                            strikethrough: p.strike.then(|| StrikethroughStyle { thickness: px(1.), color: None }),
                        };
                        let ascii = p.text.is_ascii();
                        let line = window.text_system().shape_line(p.text.into(), px(FONT_SIZE), &[run], ascii.then_some(cell.width));
                        let _ = line.paint(at(p.row, p.col), cell.height, TextAlign::Left, None, window, cx);
                    }
                    if let (Some(m), Some((row, col, _))) = (marked, frame.cursor) {
                        let run = TextRun { len: m.len(), font: theme::mono(), color: theme::t1(), background_color: Some(theme::plate3()), underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }), strikethrough: None };
                        let line = window.text_system().shape_line(m.into(), px(FONT_SIZE), &[run], None);
                        let _ = line.paint_background(at(row, col), cell.height, TextAlign::Left, None, window, cx);
                        let _ = line.paint(at(row, col), cell.height, TextAlign::Left, None, window, cx);
                    }
                },
            ).size_full())
            .context_menu(move |m, _, cx| {
                let t = me3.read(cx);
                if let Some((_, _, _, l)) = t.link.clone().filter(|l| !l.3.starts_with('[')) { let me = me3.clone(); return path_menu(m, l, move |d, l, cx| me.update(cx, |_, cx| cx.emit(TermEvent::Act(d, l)))); }
                let (a, b, picked) = (me3.clone(), me3.clone(), t.selected());
                let m = match picked { Some(p) => m.item(PopupMenuItem::new("Copy").on_click(move |_, _, cx| { cx.write_to_clipboard(ClipboardItem::new_string(p.clone())); a.update(cx, |t, cx| { t.term.selection = None; cx.notify(); }) })), None => m };
                if t.closed { return m.item(PopupMenuItem::new("Copy all").on_click(move |_, _, cx| { let all = b.read(cx).rows(usize::MAX).join("\n"); cx.write_to_clipboard(ClipboardItem::new_string(all.trim_end().into())); })); }
                m.item(PopupMenuItem::new("Paste").on_click(move |_, _, cx| b.update(cx, |t, cx| t.paste_clipboard(cx))))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    fn m(c: bool, s: bool, a: bool) -> Modifiers { Modifiers { control: c, shift: s, alt: a, ..Default::default() } }
    #[test]
    fn broken_lines_are_joined_again() {
        let u = |v: &[&str], cols| unwrapped(&v.iter().map(|l| (l.to_string(), l.chars().count())).collect::<Vec<_>>(), cols);
        assert_eq!(u(&["one", "two", "", "three"], 40), "one\ntwo\n\nthree");
        assert_eq!(u(&["aaaa bbbb cccc", "dddddd"], 23), "aaaa bbbb cccc dddddd");
        assert_eq!(u(&["aaaa bbbb cccc", "dddd"], 23), "aaaa bbbb cccc\ndddd");
        assert_eq!(u(&["https://a.dev/one/tw", "o/three/four"], 23), "https://a.dev/one/two/three/four");
    }
    #[test]
    fn links_under_the_mouse() {
        let at = |s: &str, word: &str| { let c: Vec<char> = s.chars().collect(); link_at(&c, s[..s.find(word).unwrap()].chars().count()).map(|x| x.2) };
        let is = |v: Option<String>, w: &str| assert_eq!(v.as_deref(), Some(w));
        is(at("● Update(src\\ui\\a.rs)", "ui"), "src\\ui\\a.rs");
        is(at("see https://a.dev/x?y=1.", "dev"), "https://a.dev/x?y=1");
        is(at("wrote C:\\Users\\me\\b.txt:12, ok", "me"), "C:\\Users\\me\\b.txt:12");
        is(at("open \"C:\\My Files\\b.txt\" now", "Files"), "C:\\My Files\\b.txt");
        is(at("look [Image #12] here", "#12"), "[Image #12]");
        is(at("in main.rs:7 there", "main"), "main.rs:7");
        assert_eq!(at("just some words", "some"), None);
        assert_eq!(at("took 1.5 s 3/4", "1.5"), None);
        assert_eq!(at("took 1.5 s 3/4", "3/4"), None);
    }
    #[test]
    fn special_keys_send_what_the_old_terminal_sent() {
        let k = |k, md, ch| key_bytes(k, &md, ch, false);
        assert_eq!(k("enter", m(false, false, false), None).as_deref(), Some("\r"));
        assert_eq!(k("enter", m(false, true, false), None).as_deref(), Some("\x1b[13;2u"));
        assert_eq!(k("c", m(true, false, false), None).as_deref(), Some("\x03"));
        assert_eq!(k("up", m(true, false, false), None).as_deref(), Some("\x1b[1;5A"));
        assert_eq!(k("tab", m(false, true, false), None).as_deref(), Some("\x1b[Z"));
        assert_eq!(k("q", m(true, false, true), Some("@")), None); // AltGr+Q on a German keyboard
        assert_eq!(k("a", m(false, false, false), Some("a")), None);
        assert_eq!(key_bytes("up", &m(false, false, false), None, true).as_deref(), Some("\x1bOA"));
    }
}
