// public/plan-parser.js: plan-tracker.md and todos.md as data (the page has its own copy).
//
// A tracker is markdown: every level-2 heading is a phase, the "- [ ]" lines under it are
// its items. A heading may carry its own checkbox ("## [x] Phase 1: ..."). A phase is done
// when its heading is ticked, or when it has items and all of them are ticked. A tracker
// with no level-2 headings is read as one phase per top-level item.
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;

// JavaScript's `.` does not match \r, \n,   or  .
static CHECKBOX_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(\s*[-*]\s+\[)( |x|X)(\]\s*)([^\r\n\u{2028}\u{2029}]*)$").unwrap());
static HEADING_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(#{1,6})(\s+)(?:\[( |x|X)\]\s+)?([^\r\n\u{2028}\u{2029}]*)$").unwrap());

/// String(text).split(/\r?\n/)
pub fn split_lines(text: &str) -> Vec<String> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
}

/// String.prototype.trim (JS also trims \u{FEFF})
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}')
}

#[derive(Clone)]
pub struct Item {
    pub line: usize,
    pub text: String,
    pub done: bool,
}
impl Item {
    fn to_json(&self) -> Value {
        json!({ "line": self.line, "text": self.text, "done": self.done })
    }
}

fn item_at(lines: &[String], i: usize) -> Option<Item> {
    let c = CHECKBOX_RE.captures(&lines[i])?;
    Some(Item { line: i, text: js_trim(&c[4]).to_string(), done: &c[2] != " " })
}

pub struct Phase {
    pub title: String,
    pub line: usize,
    pub heading_done: Option<bool>,
    pub items: Vec<Item>,
    pub single: bool,
    pub ticked: usize,
    pub done: bool,
}
impl Phase {
    fn to_json(&self) -> Value {
        let mut v = json!({
            "title": self.title, "line": self.line, "headingDone": self.heading_done,
            "items": self.items.iter().map(Item::to_json).collect::<Vec<_>>(),
            "ticked": self.ticked, "done": self.done,
        });
        if self.single {
            v["single"] = json!(true);
        }
        v
    }
}

pub fn parse_plan_phases(content: &str) -> Vec<Phase> {
    let mut phases: Vec<Phase> = vec![];
    if content.is_empty() {
        return phases;
    }
    let lines = split_lines(content);
    let mut saw_heading = false;
    for i in 0..lines.len() {
        if let Some(h) = HEADING_RE.captures(&lines[i]) {
            if h[1].len() == 2 {
                saw_heading = true;
                phases.push(Phase {
                    title: js_trim(&h[4]).to_string(),
                    line: i,
                    heading_done: h.get(3).map(|m| m.as_str() != " "),
                    items: vec![],
                    single: false,
                    ticked: 0,
                    done: false,
                });
                continue;
            }
        }
        if let Some(item) = item_at(&lines, i) {
            if let Some(cur) = phases.last_mut() {
                cur.items.push(item);
            }
        }
    }
    if !saw_heading {
        // No phases written yet: each top-level item stands for one.
        for i in 0..lines.len() {
            if let Some(item) = item_at(&lines, i) {
                if !lines[i].starts_with(|c: char| c.is_whitespace()) {
                    phases.push(Phase { title: item.text, line: i, heading_done: Some(item.done), items: vec![], single: true, ticked: 0, done: false });
                }
            }
        }
    }
    for p in phases.iter_mut() {
        p.ticked = p.items.iter().filter(|it| it.done).count();
        p.done = p.heading_done == Some(true) || (p.heading_done.is_none() && !p.items.is_empty() && p.items.iter().all(|it| it.done));
    }
    phases
}

pub fn parse_plan(content: &str) -> Value {
    let phases = parse_plan_phases(content);
    let done = phases.iter().filter(|p| p.done).count();
    let next = phases.iter().find(|p| !p.done).map(Phase::to_json).unwrap_or(Value::Null);
    json!({
        "phases": phases.iter().map(Phase::to_json).collect::<Vec<_>>(),
        "done": done, "total": phases.len(), "next": next,
    })
}

pub fn parse_todo_items(content: &str) -> Vec<Item> {
    if content.is_empty() {
        return vec![];
    }
    let lines = split_lines(content);
    (0..lines.len()).filter_map(|i| item_at(&lines, i)).collect()
}

pub fn parse_todos(content: &str) -> Value {
    Value::Array(parse_todo_items(content).iter().map(Item::to_json).collect())
}

pub struct Edit {
    pub content: String,
    pub text: String,
    pub previous: Option<String>,
}

/// Tick or untick one line: an item, or a heading (a heading without a checkbox gets one).
/// Other lines stay byte-for-byte (line endings become \n, as in the JS).
pub fn toggle_line(content: &str, line_no: f64, done: bool) -> Option<Edit> {
    let mut lines = split_lines(content);
    let idx = line_index(line_no, lines.len())?;
    let line = lines[idx].clone();
    if let Some(c) = CHECKBOX_RE.captures(&line) {
        let text = js_trim(&c[4]).to_string();
        lines[idx] = format!("{}{}{}{}", &c[1], if done { "x" } else { " " }, &c[3], &c[4]);
        return Some(Edit { content: lines.join("\n"), text, previous: None });
    }
    if let Some(h) = HEADING_RE.captures(&line) {
        let text = js_trim(&h[4]).to_string();
        lines[idx] = format!("{}{}[{}] {}", &h[1], &h[2], if done { "x" } else { " " }, &h[4]);
        return Some(Edit { content: lines.join("\n"), text, previous: None });
    }
    None
}

/// Replace the text of one checkbox line, keeping its indent, bullet and tick.
pub fn set_line_text(content: &str, line_no: f64, text: &str) -> Option<Edit> {
    let mut lines = split_lines(content);
    let idx = line_index(line_no, lines.len())?;
    let c = CHECKBOX_RE.captures(&lines[idx])?;
    let clean = js_trim(text).to_string();
    if clean.is_empty() {
        return None;
    }
    let previous = js_trim(&c[4]).to_string();
    let new_line = format!("{}{}{}{}", &c[1], &c[2], &c[3], clean);
    lines[idx] = new_line;
    Some(Edit { content: lines.join("\n"), text: clean, previous: Some(previous) })
}

/// lines[lineNo] for a JavaScript number: only a whole, in-range index finds a line.
fn line_index(n: f64, len: usize) -> Option<usize> {
    if n.is_nan() || n < 0.0 || n.fract() != 0.0 || n >= len as f64 {
        return None;
    }
    Some(n as usize)
}

/// Append "- [ ] text" at the end, starting the file with a heading when it is empty.
pub fn append_item(content: &str, text: &str, heading: &str) -> String {
    let mut out = content.to_string();
    if js_trim(&out).is_empty() {
        out = if heading.is_empty() { String::new() } else { format!("# {heading}\n\n") };
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    format!("{out}- [ ] {}\n", js_trim(text))
}

/// Item texts that are ticked, for diffing two versions of a file (a Set in the JS: unique,
/// in insertion order).
pub fn ticked_texts(content: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    let todos = parse_todo_items(content).into_iter().filter(|it| it.done).map(|it| it.text);
    let phases = parse_plan_phases(content).into_iter().filter(|p| p.heading_done == Some(true)).map(|p| p.title);
    for t in todos.chain(phases) {
        if seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_and_todos() {
        let t = "# P\n\n## Phase 1: a\n- [x] one\n- [ ] two\n## [x] Phase 2: b\n  - [ ] nested\n## Phase 3\n- [X] done\r\n";
        let p = parse_plan(t);
        assert_eq!(p["total"], 3);
        assert_eq!(p["done"], 2);
        assert_eq!(p["next"]["title"], "Phase 1: a");
        assert_eq!(p["phases"][0]["ticked"], 1);
        assert_eq!(p["phases"][1]["headingDone"], true);
        assert_eq!(p["phases"][0]["headingDone"], Value::Null);
        let flat = parse_plan("- [ ] a\n  - [x] b\n* [x] c");
        assert_eq!(flat["total"], 2);
        assert_eq!(flat["phases"][1]["single"], true);
        assert_eq!(flat["phases"][1]["done"], true);
        assert_eq!(parse_todos("- [ ] a\nx\n- [x]   b  ").as_array().unwrap().len(), 2);
        let e = toggle_line(t, 4.0, true).unwrap();
        assert!(e.content.contains("- [x] two"));
        assert_eq!(e.text, "two");
        let h = toggle_line("## Phase 1", 0.0, true).unwrap();
        assert_eq!(h.content, "## [x] Phase 1");
        assert!(toggle_line("plain", 0.0, true).is_none());
        assert!(toggle_line("- [ ] a", 1.5, true).is_none());
        let s = set_line_text("  - [x] old", 0.0, " new ").unwrap();
        assert_eq!(s.content, "  - [x] new");
        assert_eq!(s.previous.as_deref(), Some("old"));
        assert_eq!(append_item("", "x", "H"), "# H\n\n- [ ] x\n");
        assert_eq!(append_item("a", " y ", "H"), "a\n- [ ] y\n");
        let tt = ticked_texts(t);
        assert!(tt.iter().any(|x| x == "one") && tt.iter().any(|x| x == "Phase 2: b") && !tt.iter().any(|x| x == "two"));
    }
}
