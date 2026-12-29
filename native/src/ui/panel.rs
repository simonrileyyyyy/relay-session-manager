// Claude Code's own panels (/config, /mcp, /permissions, questions, approvals …) read from its screen.
// They all share one shape: a full-width rule, a title (sometimes with tabs), the content, and a
// line of key hints. parse() reads that shape, so new panels work without code here.
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};

/// A piece of a line and its look: i inverse, b bold, d dim, B<hex> background, f<hex> colour.
pub type Run = (String, String);
#[derive(Clone, Default)]
pub struct Screen { pub lines: Vec<Vec<Run>>, pub cols: usize, pub cy: usize, /// the cursor is hidden: its place says nothing
    pub hidden: bool }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row { pub key: String, pub label: String, pub meta: String, pub desc: String, pub n: Option<u32>, pub cur: bool, pub boxed: bool, pub on: bool, pub now: bool, pub free: bool }
#[derive(Clone, Debug, PartialEq)]
pub enum Line { Row(Row), Head(String), More(i32, String) }
#[derive(Clone, Debug, PartialEq)]
pub enum Block { Rows(Vec<Line>), Head(String), Text(String), Pairs(Vec<(String, String)>, usize), Meter(u32, String), Qr(Vec<String>), Pre(Vec<String>), Code(Vec<String>) }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Field { pub value: String, pub placeholder: String, pub focused: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Hint { pub key: String, pub desc: String }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Panel {
    pub side: bool, pub id: String, pub title: String, pub sub: Option<String>, pub tabs: Option<(Vec<String>, usize)>, pub search: Option<Field>, pub input: Option<Field>,
    pub blocks: Vec<Block>, pub hints: Vec<Hint>, pub in_list: bool, pub slider: bool, pub ask: bool,
}

macro_rules! re { ($n:ident, $r:expr) => { static $n: Lazy<Regex> = Lazy::new(|| Regex::new(&$r).unwrap()); }; }
const KEY: &str = r"(?:esc|enter|return|space|tab|shift\+tab|↑/↓|←/→|[↑↓←→]|/|ctrl\+[a-z](?: [a-z](?:/[a-z])*)?|[a-z])";
re!(HINT_START, format!(r"(?i)^\s*(?:{KEY} (?:twice )?to |type to |press (?:any key|enter))"));
re!(HINT_PART, format!(r"(?i)^({KEY}) to (.+)$"));
re!(IDLE, r"(?i)(?:mode|permissions|edits) on\b|\? for shortcuts");
re!(PRESS, r"(?i)press (any key|enter)");
re!(WS, r"\s+");
re!(GAP, r"\s{2,}");
re!(WIDE_GAP, r"\S\s{2,}\S");
re!(MORE, r"^([↑↓])\s*(\d[\d,]*) more");
re!(NUMBERED, r"^(\d{1,2})\.\s+");
re!(BOXED, r"^\[\s?([✓✔√xX*]?)\s?\]\s+");
re!(FREE, r"(?i)^(type something|type your own|something else)\b");
re!(PCT, r"(\d{1,3})%");
re!(PAIR, r"^(\S.{0,40}?:)\s{2,}(\S.*)$");
re!(DRAWN, r"[│┌└├▲]|─{5,}");
re!(FMT_BG, r"[fB][0-9a-f]+");

fn text_of(l: &[Run]) -> String { l.iter().map(|r| r.0.as_str()).collect::<String>().trim_end().to_string() }
fn indent(t: &str) -> usize { t.chars().take_while(|c| c.is_whitespace()).count() }
fn len(t: &str) -> usize { t.chars().count() }
fn is_rule(t: &str, cols: usize) -> bool {
    let v = t.trim();
    let n = v.chars().filter(|c| *c == '─').count();
    v.starts_with("───") && len(v) as f32 >= cols as f32 * 0.85 && n as f32 >= len(v) as f32 * 0.5
}
fn muted(f: &str) -> bool {
    if FMT_BG.replace_all(f, "").contains('d') { return true; }
    let Some(h) = f.len().checked_sub(7).and_then(|i| f.get(i..)).and_then(|h| h.strip_prefix('f')) else { return false };
    let Ok(n) = u32::from_str_radix(h, 16) else { return false };
    let c = [n >> 16, (n >> 8) & 255, n & 255];
    c.iter().max().unwrap() - c.iter().min().unwrap() < 14 && c[0] > 60 && c[0] < 200
}
fn bold(f: &str) -> bool { f.trim_start_matches('i').starts_with('b') }
fn lit(f: &str) -> bool { f.starts_with('i') || f.contains('B') }
/// "  ❯ Name": how many characters stand before the name.
fn mark(t: &str) -> Option<usize> {
    let i = indent(t);
    let mut c = t.chars().skip(i);
    if !matches!(c.next(), Some('❯' | '›')) { return None; }
    let gap = c.take_while(|c| c.is_whitespace()).count();
    (gap > 0 && len(t) > i + 1 + gap).then_some(i + 1 + gap)
}
fn filled(l: &[Run]) -> Vec<&Run> { l.iter().filter(|r| !r.0.trim().is_empty()).collect() }

impl Panel {
    pub fn has(&self, key: &str, words: &[&str]) -> bool { self.hints.iter().any(|h| h.key == key && (words.is_empty() || words.iter().any(|w| h.desc.contains(w)))) }
    pub fn hint(&self, key: &str) -> Option<&Hint> { self.hints.iter().find(|h| h.key == key) }
    pub fn rows(&self) -> Vec<&Row> {
        self.blocks.iter().filter_map(|b| if let Block::Rows(l) = b { Some(l) } else { None }).flatten().filter_map(|l| if let Line::Row(r) = l { Some(r) } else { None }).collect()
    }
    /// What clicking a row presses once the cursor is on it.
    pub fn press_for(&self, r: &Row) -> &'static str {
        let space = self.has("space", &["toggle", "change", "select"]);
        let enter = self.hint("enter");
        if space && r.boxed && !enter.is_some_and(|e| e.desc.contains("select") || e.desc.contains("view")) { return " "; }
        if space && enter.is_none() && (!r.meta.is_empty() || r.label.starts_with(['✔', '✓', '✘', '◯'])) { return " "; }
        "\r"
    }
}

/// The /btw box floats above the normal message box.
fn side_box(texts: &[String]) -> Option<Panel> {
    let b = texts.iter().rposition(|t| { let v = t.trim(); v.starts_with("╰─") && v.ends_with("─╯") })?;
    let a = texts[..b].iter().rposition(|t| { let v = t.trim(); v.starts_with("╭─") && v.ends_with('╮') && v.contains('✕') })?;
    let inner: Vec<String> = texts[a + 1..b].iter().map(|t| { let v = t.trim(); let v = v.strip_prefix('│').unwrap_or(v); let v = v.strip_prefix(' ').unwrap_or(v); v.strip_suffix('│').unwrap_or(v).trim_end().to_string() }).collect();
    let r = inner.iter().rposition(|t| { let v = t.trim(); len(v) >= 8 && v.chars().all(|c| c == '─') })?;
    Some(Panel { side: true, id: "side".into(), title: "Side question".into(), blocks: vec![Block::Text(inner[..r].join("\n").trim().to_string())], ..Default::default() })
}

pub fn parse(s: &Screen) -> Option<Panel> {
    let (lines, cols, cy) = (&s.lines, s.cols, s.cy);
    let texts: Vec<String> = lines.iter().map(|l| text_of(l)).collect();
    let end = texts.iter().rposition(|t| !t.trim().is_empty())? + 1;
    if let Some(p) = side_box(&texts[..end]) { return Some(p); }
    let top = texts[..end].iter().rposition(|t| is_rule(t, cols))?;
    if top + 1 >= end { return None; }
    // the normal message box sits between two rules
    if let Some(i) = (top.saturating_sub(40)..top).rev().find(|i| is_rule(&texts[*i], cols)) { if texts[i + 1].trim_start().starts_with(['❯', '›', '>', '!', '#', '&']) { return None; } }
    if texts[top + 1].trim_start().starts_with('❯') { return None; }
    // the key hints: the last block that starts with one
    let mut foot = (top + 1..end).rev().find(|i| HINT_START.is_match(&texts[*i]))?;
    while foot - 1 > top && HINT_START.is_match(&texts[foot - 1]) { foot -= 1; }
    let mut foot_end = foot;
    while foot_end + 1 < end && !texts[foot_end + 1].trim().is_empty() { foot_end += 1; }
    if IDLE.is_match(&texts[foot..end].join("\n")) { return None; }
    let hint_text = texts[foot..=foot_end].iter().map(|t| t.trim()).collect::<Vec<_>>().join(" ");
    let hints: Vec<Hint> = WS.replace_all(&hint_text, " ").trim().split(" · ").filter_map(|p| HINT_PART.captures(p.trim()).map(|m| Hint { key: m[1].to_lowercase(), desc: m[2].trim().to_string() })).collect();
    if hints.is_empty() && !PRESS.is_match(&hint_text) { return None; }
    let mut out = Panel { hints, ..Default::default() };
    let mut used: HashSet<usize> = (foot..=foot_end).collect();

    // title, and tabs beside it
    let mut t0 = top + 1;
    while t0 < foot && texts[t0].trim().is_empty() { t0 += 1; }
    if t0 < foot {
        let runs = &lines[t0];
        match runs.iter().position(|r| lit(&r.1) && !r.0.trim().is_empty()) {
            Some(k) if k > 0 => {
                let first = runs.iter().find(|r| !r.0.trim().is_empty()).map(|r| r.0.trim()).unwrap_or("");
                let head = GAP.split(first).next().unwrap_or("").to_string();
                let line = texts[t0].trim();
                let words: Vec<String> = GAP.split(line.strip_prefix(head.as_str()).unwrap_or(line).trim()).filter(|w| !w.is_empty()).map(String::from).collect();
                let on = words.iter().position(|w| w == runs[k].0.trim()).unwrap_or(0);
                out.title = head;
                out.tabs = Some((words, on));
            }
            _ => out.title = texts[t0].trim().to_string(),
        }
        used.insert(t0);
    }
    // stays put while the arrow moves; the hints and the heading below may not
    out.id = match &out.tabs { Some((_, a)) => format!("{}|{a}", out.title), None => out.title.clone() };
    out.ask = out.title == "Ask" || out.title.starts_with("Ask ");

    // rows the arrow keys move through
    let mut cur = (cy > top && cy < foot && mark(&texts[cy]).is_some()).then_some(cy);
    out.in_list = cur.is_some() || cy > foot_end; // parked under the panel: the list has the keys (not the tabs or the search box)
    if cur.is_none() { cur = (t0..foot).find(|i| mark(&texts[*i]).is_some()); }
    let mut row_at: HashMap<usize, Line> = HashMap::new();
    if let Some(cur) = cur {
        // names start two past the arrow, whatever the arrow points at ("Next" sits further in)
        let at = |i: usize| indent(&texts[i]) + if mark(&texts[i]).is_some() { 2 } else { 0 };
        let body = |i: usize| match mark(&texts[i]) { Some(m) => texts[i].chars().skip(m).collect::<String>().trim().to_string(), None => texts[i].trim().to_string() };
        let blank = |i: usize| texts[i].trim().is_empty();
        let col = at(cur);
        let (mut a, mut b) = (cur, cur);
        while a > t0 + 1 && !used.contains(&(a - 1)) && (blank(a - 1) || at(a - 1) >= col) && !texts[a - 1].trim_start().starts_with('⌕') { a -= 1; }
        while b + 1 < foot && !used.contains(&(b + 1)) && (blank(b + 1) || at(b + 1) >= col) { b += 1; }
        // the cursor can rest on the row it left; hidden, it can rest anywhere and the hints say who has the keys
        out.in_list |= (a..=b).contains(&cy) || s.hidden && !(out.has("↓", &["navigate"]) && (out.has("←/→", &["switch"]) || out.has("↑", &["switch"])));
        // "✔ Dark mode" with the other choices indented past the tick: the tick marks the current one
        let ticked = body(cur).starts_with(['✔', '✓']) && (a..=b).any(|i| indent(&texts[i]) == col + 2 && mark(&texts[i]).is_none() && !blank(i) && !filled(&lines[i]).iter().all(|r| muted(&r.1)));
        let mut last: Option<usize> = None;
        for i in a..=b {
            if blank(i) { continue; }
            let (c, t) = (at(i), body(i));
            if let Some(m) = MORE.captures(&t) {
                let upward = &m[1] == "↑";
                row_at.insert(i, Line::More(if upward { -1 } else { 1 }, format!("{} more {}", &m[2], if upward { "above" } else { "below" })));
                last = None;
                continue;
            }
            let runs = filled(&lines[i]);
            let is_cur = mark(&texts[i]).is_some();
            let step = ["Next", "Submit", "Continue", "Done"].contains(&t.as_str());
            if !is_cur && !step && c == col && runs.first().is_some_and(|r| bold(&r.1)) && !t.starts_with(['✔', '✓', '⚠', '✘', '◯']) { row_at.insert(i, Line::Head(t)); last = None; continue; }
            let quiet = !is_cur && !WIDE_GAP.is_match(&t) && !NUMBERED.is_match(&t) && !runs.is_empty() && runs.iter().all(|r| muted(&r.1));
            // Rewind: under each message, right below it, stands what changed since
            if out.title == "Rewind" && !is_cur && i > 0 && last == Some(i - 1) && !NUMBERED.is_match(&t) { if let Some(Line::Row(r)) = row_at.get_mut(&(i - 1)) { r.desc = t; used.insert(i); last = None; continue; } }
            if !step && !(ticked && c == col + 2 && !quiet) && (c > col || quiet) {
                if let Some(Line::Row(r)) = last.and_then(|l| row_at.get_mut(&l)) { if !r.desc.is_empty() { r.desc.push(' '); } r.desc.push_str(&t); used.insert(i); continue; }
                if !(ticked && c == col + 2) { row_at.insert(i, Line::Head(t)); continue; }
            }
            let mut r = Row { cur: i == cur, ..Default::default() };
            let mut x = t.as_str();
            let mut num = String::new();
            if let Some(m) = NUMBERED.captures(x) { r.n = m[1].parse().ok(); num = format!("{} ", m[0].trim()); x = &x[m[0].len()..]; }
            if let Some(m) = BOXED.captures(x) { r.boxed = true; r.on = !m[1].is_empty(); x = &x[m[0].len()..]; }
            if ticked { if let Some(y) = x.strip_prefix("✔ ").or(x.strip_prefix("✓ ")) { r.now = true; x = y; } }
            let mut parts = GAP.split(x);
            r.label = parts.next().unwrap_or("").to_string();
            r.meta = parts.collect::<Vec<_>>().join("  ");
            if let Some(l) = r.label.strip_suffix(" ✔") { r.label = l.to_string(); r.now = true; }
            r.key = format!("{num}{}", r.label);
            r.free = FREE.is_match(&r.label);
            row_at.insert(i, Line::Row(r));
            last = Some(i);
        }
    }

    // the rest, in order: search box, text input, headings, tables, meters, prose
    let mut b: Option<Block> = None;
    let mut code = false;
    macro_rules! flush { () => { if let Some(x) = b.take() { out.blocks.push(x); } }; }
    for i in t0..end {
        if let Some(r) = row_at.remove(&i) {
            if let Some(Block::Rows(l)) = &mut b { l.push(r); } else { flush!(); b = Some(Block::Rows(vec![r])); }
            continue;
        }
        if used.contains(&i) { continue; }
        let (t, v) = (&texts[i], texts[i].trim());
        if v.is_empty() { if !matches!(b, Some(Block::Rows(_) | Block::Code(_))) { flush!(); } continue; }
        if len(v) >= 10 && v.chars().all(|c| c == '╌') { code = !code; flush!(); if code { b = Some(Block::Code(vec![])); } continue; }
        if let Some(Block::Code(l)) = &mut b { l.push(t.clone()); continue; }
        let runs = filled(&lines[i]);
        let quiet_end = runs.last().is_some_and(|r| muted(&r.1));
        if let Some(q) = v.strip_prefix('⌕') {
            let q = q.trim().to_string();
            out.search = Some(if quiet_end { Field { placeholder: q, focused: cy == i && !s.hidden, ..Default::default() } } else { Field { value: q, placeholder: "Search".into(), focused: cy == i && !s.hidden } });
            continue;
        }
        if (v == ">" || v.starts_with("> ")) && (cy == i || out.input.is_none()) {
            let q = v[1..].trim().to_string();
            out.input = Some(if quiet_end { Field { placeholder: q, ..Default::default() } } else { Field { value: q, ..Default::default() } });
            continue;
        }
        let dots = v.chars().filter(|c| ('\u{2800}'..='\u{28ff}').contains(c)).count();
        if dots as f32 > v.chars().filter(|c| !c.is_whitespace()).count() as f32 * 0.4 { continue; } // decoration
        if v.contains(['▲', '◆']) && v.contains("─────") { out.slider = true; }
        if let Some(m) = PCT.captures(v).filter(|_| v.contains(['█', '▌', '░', '▓', '▏', '▎', '▍', '▋', '▊', '▉'])) {
            flush!();
            out.blocks.push(Block::Meter(m[1].parse().unwrap_or(0), v.trim_start_matches(|c: char| c.is_whitespace() || "█▌░▓▏▎▍▋▊▉┃".contains(c)).to_string()));
            continue;
        }
        if len(v) > 15 && v.chars().all(|c| "█▀▄ ".contains(c)) { if let Some(Block::Qr(l)) = &mut b { l.push(t.clone()); } else { flush!(); b = Some(Block::Qr(vec![t.clone()])); } continue; }
        if v.contains("←/→ to adjust") { out.slider = true; flush!(); out.blocks.push(Block::Text(v.replace("←/→ to adjust", "").trim().to_string())); continue; }
        if let Some(m) = PAIR.captures(v) {
            let row = (m[1].trim_end_matches(':').to_string(), m[2].to_string());
            let at = len(t) - len(&m[2]);
            if let Some(Block::Pairs(l, x)) = &mut b { l.push(row); *x = at; } else { flush!(); b = Some(Block::Pairs(vec![row], at)); }
            continue;
        }
        if let Some(Block::Pairs(l, at)) = &mut b { if indent(t) >= *at { if let Some(x) = l.last_mut() { x.1.push(' '); x.1.push_str(v); } continue; } }
        if !runs.is_empty() && runs.iter().all(|r| bold(&r.1)) && len(v) < 60 { flush!(); out.blocks.push(Block::Head(v.to_string())); continue; }
        if WIDE_GAP.is_match(v) || DRAWN.is_match(v) || matches!(b, Some(Block::Pre(_))) { if let Some(Block::Pre(l)) = &mut b { l.push(t.clone()); } else { flush!(); b = Some(Block::Pre(vec![t.clone()])); } continue; }
        if let Some(Block::Text(p)) = &mut b { if !p.ends_with(['/', '\\']) { p.push(' '); } p.push_str(v); } else { flush!(); b = Some(Block::Text(v.to_string())); }
    }
    flush!();
    if out.has("←/→", &["adjust"]) { out.slider = true; }
    for b in &mut out.blocks {
        if let Block::Pre(l) | Block::Code(l) | Block::Qr(l) = b {
            while l.first().is_some_and(|x| x.trim().is_empty()) { l.remove(0); }
            let m = l.iter().filter(|x| !x.trim().is_empty()).map(|x| indent(x)).min().unwrap_or(0);
            for x in l.iter_mut() { *x = x.chars().skip(m).collect(); }
        }
    }
    // an approval reads best with its question as the heading
    let first_text = |b: &[Block]| b.iter().position(|b| matches!(b, Block::Text(_)));
    if !out.ask && !out.title.ends_with('?') {
        if let Some(ri) = out.blocks.iter().position(|b| matches!(b, Block::Rows(_))).filter(|r| *r > 0) {
            if let Block::Text(q) = &out.blocks[ri - 1] { if q.ends_with('?') && len(q) < 160 { let q = q.clone(); out.ask = true; out.sub = Some(std::mem::replace(&mut out.title, q)); out.blocks.remove(ri - 1); } }
        }
    }
    if out.title.starts_with("Ask · ") || (out.title == "Ask" && out.tabs.is_some()) {
        out.title = match first_text(&out.blocks) { Some(i) => match out.blocks.remove(i) { Block::Text(t) => t, _ => unreachable!() }, None => out.tabs.as_ref().and_then(|(t, a)| t.get(*a).cloned()).unwrap_or("Claude is asking".into()) };
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    // real screens captured from Claude Code 2.1.354
    static ALL: Lazy<Value> = Lazy::new(|| serde_json::from_str(include_str!("testdata/claude-panels.json")).unwrap());
    fn screen(n: &str) -> Screen {
        let v = &ALL[n];
        assert!(v.is_object(), "no screen {n}");
        let run = |r: &Value| (r[0].as_str().unwrap().to_string(), r[1].as_str().unwrap().to_string());
        Screen { hidden: false, cols: v["cols"].as_u64().unwrap() as usize, cy: v["cy"].as_u64().unwrap() as usize, lines: v["lines"].as_array().unwrap().iter().map(|l| l.as_array().unwrap().iter().map(run).collect()).collect() }
    }
    fn read(n: &str) -> Panel { parse(&screen(n)).unwrap_or_else(|| panic!("{n} not read")) }
    fn labels(p: &Panel) -> Vec<String> { p.rows().iter().map(|r| r.label.clone()).collect() }
    fn line(s: &Screen, f: impl Fn(&str) -> bool) -> usize { s.lines.iter().position(|l| f(&text_of(l))).unwrap() }

    #[test]
    fn the_normal_message_box_is_not_a_panel() { assert!(parse(&screen("idle")).is_none()); }
    #[test]
    fn tabs_search_and_rows() {
        let p = read("config");
        assert_eq!(p.tabs, Some((["Status", "Config", "Usage", "Stats"].map(String::from).to_vec(), 1)));
        assert_eq!(p.search.as_ref().unwrap().placeholder, "Search settings…");
        assert_eq!((p.rows()[0].label.as_str(), p.rows()[0].meta.as_str()), ("Auto-compact", "on"));
        assert!(!p.in_list, "typing goes to the search box, so Enter must not hit a row");
        assert_eq!(read("permissions").tabs.unwrap().0[1], "Allow");
    }
    #[test]
    fn a_tick_marks_the_current_choice() {
        let p = read("theme");
        assert_eq!(p.rows().len(), 8);
        assert_eq!(p.rows().iter().filter(|r| r.now).map(|r| r.label.as_str()).collect::<Vec<_>>(), ["Dark mode"]);
    }
    #[test]
    fn questions() {
        let p = read("ask-single");
        assert_eq!(labels(&p), ["Red", "Green", "Blue", "Type something else"]);
        assert_eq!(p.title, "Which color?");
        assert!(p.ask && p.rows()[3].free);
        let m = read("ask-multi-1");
        assert_eq!(labels(&m), ["Cheese", "Olives", "Corn", "Type something else", "Next"]);
        assert_eq!((m.press_for(m.rows()[0]), m.press_for(m.rows()[4])), (" ", "\r"));
        assert_eq!(labels(&read("ask-multi-4")), ["Submit answers", "Cancel"]);
    }
    #[test]
    fn the_list_stays_whole_with_the_arrow_on_an_indented_row() {
        let mut s = screen("ask-multi-1");
        let (from, to) = (line(&s, |t| t.contains('❯')), line(&s, |t| t.starts_with(' ') && t.trim().starts_with("Next")));
        for r in &mut s.lines[from] { r.0 = r.0.replace('❯', " "); }
        s.lines[to] = vec![("  ❯    Next".into(), "b".into())];
        s.cy = to;
        let p = parse(&s).unwrap();
        assert_eq!((p.title.as_str(), p.rows().len(), p.rows()[4].cur, p.in_list), ("Which toppings?", 5, true, true));
        s.cy = from; // the row the arrow just left
        assert!(parse(&s).unwrap().in_list);
        (s.cy, s.hidden) = (0, true); // hidden: wherever it is
        assert!(parse(&s).unwrap().in_list);
        s.hidden = false;
        s.cy = s.lines.len() + 1; // Claude Code parks the cursor below the panel here
        assert!(parse(&s).unwrap().in_list);
    }
    #[test]
    fn an_approval_shows_its_question_and_the_command() {
        let p = read("perm-bash");
        assert!(p.ask && p.title == "Do you want to proceed?");
        assert!(p.blocks.contains(&Block::Code(vec!["npm view left-pad version".into()])), "{:?}", p.blocks);
        assert_eq!(p.rows().len(), 3);
        // on "No" the hints lose "tab to amend": still the same panel, with the same heading
        let mut s = screen("perm-bash");
        let i = line(&s, |t| t.contains("tab to amend"));
        s.lines[i] = vec![(" esc to cancel".into(), "fa8a8a8".into())];
        let q = parse(&s).unwrap();
        assert_eq!((q.id, q.title, q.ask), (p.id, p.title, true));
    }
    #[test]
    fn sliders_inputs_and_status() {
        for n in ["effort", "autocompact", "model"] { assert!(read(n).slider, "{n}"); }
        assert!(read("model").rows()[1].now);
        assert_eq!(read("add-dir").input.unwrap().placeholder, "../other-project");
        assert!(read("workflows").rows().is_empty());
        assert!(read("mobile").blocks.iter().any(|b| matches!(b, Block::Qr(_))));
        let p = read("skl-5");
        assert_eq!(p.press_for(p.rows()[0]), " ");
        assert!(read("btw").side);
    }
}
