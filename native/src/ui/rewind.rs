//! Going back to an earlier message with Claude's own "Rewind": its list, read from the screen.
use super::panel::{Block, Line, Panel};
use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::BTreeMap;

/// What Claude's "Rewind" shows right now.
#[derive(Debug, PartialEq)]
pub enum Stage {
    /// Your messages. `at`: how many lie below the arrow, `above`: how many above it; `seen`: those on the screen, counted from below.
    List { at: usize, above: usize, seen: Vec<(usize, String)> },
    /// What to restore; the row the arrow is on.
    What(String),
}
pub fn stage(p: &Panel) -> Option<Stage> {
    if p.title != "Rewind" { return None; }
    let rows = p.rows();
    let cur = rows.iter().position(|r| r.cur)?;
    if rows.iter().any(|r| r.n.is_some()) { return Some(Stage::What(rows[cur].label.clone())); }
    let more = |d: i32| p.blocks.iter().filter_map(|b| if let Block::Rows(l) = b { Some(l) } else { None }).flatten().find_map(|l| match l { Line::More(x, t) if *x == d => t.split(' ').next()?.replace(',', "").parse::<usize>().ok(), _ => None }).unwrap_or(0);
    let below = more(1);
    let n = rows.len();
    Some(Stage::List { at: below + n - 1 - cur, above: more(-1) + cur, seen: rows.iter().enumerate().map(|(i, r)| (below + n - 1 - i, r.label.clone())).collect() })
}
/// Without the marks of pictures and pasted text, and in one line.
pub fn bare(t: &str) -> String {
    static MARK: Lazy<Regex> = Lazy::new(|| Regex::new(r"\[(?:Image|Pasted text) #\d+[^\]]*\]").unwrap());
    MARK.replace_all(t, " ").split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Is this row of the list the message `text`? Long ones are cut off, and of several lines only the first is there.
pub fn says(row: &str, text: &str) -> bool {
    let (row, all) = (bare(row), bare(text));
    if row.is_empty() || all.is_empty() { return false; }
    match row.strip_suffix('…') { Some(s) => all.starts_with(s.trim_end()), None => row == all || row == bare(text.trim().lines().next().unwrap_or("")) }
}

/// What to press next in the list.
#[derive(Debug, PartialEq)]
pub enum Step { Up(usize), Down(usize), Here, Gone }
/// Looks for the message `text` (its files in front of it or not) that has `later` others like it below it.
pub struct Search { pub texts: Vec<String>, pub later: usize, known: BTreeMap<usize, bool> }
impl Search {
    pub fn new(texts: Vec<String>, later: usize) -> Self { Self { texts, later, known: BTreeMap::new() } }
    pub fn step(&mut self, at: usize, above: usize, seen: &[(usize, String)]) -> Step {
        for (n, row) in seen { let yes = self.texts.iter().any(|t| says(row, t)); self.known.insert(*n, yes); }
        // only what is known without a hole counts
        let hit = self.known.iter().enumerate().take_while(|(i, (n, _))| i == *n).filter(|(_, (_, yes))| **yes).map(|(i, _)| i).nth(self.later);
        match hit {
            Some(n) if n == at => Step::Here,
            Some(n) if n > at => Step::Up(n - at),
            Some(n) => Step::Down(at - n),
            None if above == 0 => Step::Gone,
            None => Step::Up(above.min(seen.len().max(1))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_row_of_the_list_is_a_message() {
        assert!(says("Continue", "Continue") && !says("Continue", "Continue with it"));
        assert!(says("Sort the list by due date, and keep th…", "Sort the list by due date, and keep the rest"));
        assert!(says("Look at this and…", "Look at this and\nsecond line"));
        assert!(says("[Image #3] make it blue", "make it blue") && says("make it  blue", "make it blue"));
        assert!(!says("[Image #1]", "make it blue") && !says("(current)", ""));
    }
    /// Plays Claude's list: 9 rows of `all` on the screen, the arrow at the end that moves.
    fn walk(all: &[&str], text: &str, later: usize) -> Option<usize> {
        let mut rows: Vec<String> = all.iter().map(|s| s.to_string()).collect();
        rows.push("(current)".into());
        let (n, mut at, mut top) = (rows.len(), 0, rows.len().saturating_sub(9));
        let mut s = Search::new(vec![text.into()], later);
        for _ in 0..40 {
            let i = n - 1 - at;
            if i < top { top = i; }
            if i >= top + 9 { top = i - 8; }
            let seen: Vec<_> = (top..n.min(top + 9)).map(|k| (n - 1 - k, rows[k].clone())).collect();
            match s.step(at, i, &seen) { Step::Up(k) => at += k, Step::Down(k) => at -= k, Step::Here => return Some(i), Step::Gone => return None }
        }
        panic!("never gets there")
    }
    #[test]
    fn finds_the_right_one_of_many() {
        let steps: Vec<String> = (0..60).map(|i| if i % 7 == 3 { "continue".into() } else { format!("step {i}") }).collect();
        let all: Vec<&str> = steps.iter().map(|s| s.as_str()).collect();
        for i in [0, 1, 16, 40, 58] { assert_eq!(walk(&all, &format!("step {i}"), 0), Some(i)); }
        for (later, i) in [(0, 59), (2, 45), (7, 10), (8, 3)] { assert_eq!(walk(&all, "continue", later), Some(i)); }
        assert_eq!(walk(&all, "continue", 9), None);
        assert_eq!(walk(&all, "never said", 0), None);
        assert_eq!(walk(&["one"], "one", 0), Some(0));
    }
}
