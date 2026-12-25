//! Paths in running text. One with spaces has no clear end, so the disk says where it stops.
use once_cell::sync::Lazy;
use regex::Regex;
use std::path::Path;

static DRIVE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[A-Za-z]:[\\/]").unwrap());
static LINE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(.+?)(?::\d+){1,2}$").unwrap());

fn exists(p: &str) -> bool { p.len() > 3 && Path::new(LINE.captures(p).map_or(p, |c| c.get(1).unwrap().as_str())).exists() }

/// The longest path at the start of `s` that is really there ("C:\My Files\a.txt:12").
pub fn on_disk(s: &str) -> Option<&str> {
    let s = &s[..s.find(['"', '<', '>', '|', '*', '?', '│', '`', '\n', '\t']).unwrap_or(s.len())];
    let s = s[..s.find("  ").unwrap_or(s.len())].trim_end();
    let first = &s[..s.find(' ').unwrap_or(s.len())];
    // nothing to look for when not even the folder before the first space is there
    if !Path::new(&first[..first.rfind(['\\', '/'])? + 1]).is_dir() { return None; }
    let ends = s.char_indices().filter(|c| c.1 == ' ').map(|c| c.0).chain([s.len()]).collect::<Vec<_>>();
    ends.into_iter().rev().take(40).find_map(|e| {
        let t = s[..e].trim_end();
        let bare = t.trim_end_matches(['.', ',', ';', ':', '!', '\'', '…', ')', ']']);
        // "Copy (1)" may end in a bracket
        [t, bare].into_iter().find(|t| !t.ends_with(['.', ',', ';', ':', '!', '\'', '…', ' ']) && exists(t))
    })
}

/// The real paths that touch the middle row, also when they go on over the end of a row: (from, to, path), in columns.
pub fn in_rows(rows: [&str; 3], cols: usize) -> Vec<(usize, usize, String)> {
    let mut out: Vec<(usize, usize, String)> = vec![];
    for (r, m) in (0..2).flat_map(|r| DRIVE.find_iter(rows[r]).map(move |m| (r, m))) {
        if rows[r][..m.start()].chars().next_back().is_some_and(char::is_alphanumeric) { continue; }
        let (head, next) = (rows[r][m.start()..].trim_end(), rows[r + 1]);
        let from = rows[r][..m.start()].chars().count();
        let mut best = on_disk(head).map(|p| (p.to_string(), 0));
        // the row is full: the rest may be on the next one, cut at a space or anywhere
        let word = next.split_whitespace().next().map_or(0, |w| w.chars().count());
        if word > 0 && from + head.chars().count() + word + 3 > cols {
            for gap in [" ", ""] {
                let start = head.len() + gap.len();
                if let Some(p) = on_disk(&format!("{head}{gap}{}", next.trim())).filter(|p| p.len() > start && best.as_ref().is_none_or(|b| p.len() > b.0.len())) {
                    best = Some((p.to_string(), p[start..].chars().count()));
                }
            }
        }
        let Some((p, more)) = best else { continue };
        let len = if more > 0 { head.chars().count() } else { p.chars().count() };
        let indent = next.chars().take_while(|c| *c == ' ').count();
        if r == 1 { if !out.iter().any(|o| o.0 <= from && from < o.1) { out.push((from, from + len, p)); } }
        else if more > 0 { out.push((indent, indent + more, p)); }
    }
    out
}

/// Files of the session's folder that are named with spaces in a row ("My clip.mp4"): (from, to, name), in columns.
pub fn names_in(row: &str, dir: &str) -> Vec<(usize, usize, String)> {
    static NAME: Lazy<Regex> = Lazy::new(|| Regex::new(r"\.[A-Za-z][A-Za-z0-9]{0,5}(?::\d+){0,2}$").unwrap());
    let mut out: Vec<(usize, usize, String)> = vec![];
    if dir.is_empty() { return out; }
    // where each word starts, and whether it stands right behind the one before it
    let mut words: Vec<(usize, &str, bool)> = vec![];
    let mut at = 0;
    for w in row.split(' ') { if !w.is_empty() { words.push((at, w, at > 0 && !row[..at - 1].ends_with(' '))); } at += w.len() + 1; }
    for j in 1..words.len() {
        let end = words[j].0 + words[j].1.trim_end_matches(['.', ',', ';', ':', '!', '"', '\'', '`', ')', ']', '…']).len();
        if !NAME.is_match(&row[..end]) { continue; }
        let mut first = j;
        while first > 0 && j - first < 14 && words[first].2 { first -= 1; }
        // the longest name that is really there
        let hit = (first..j).find_map(|i| {
            let from = words[i].0 + words[i].1.len() - words[i].1.trim_start_matches(['"', '\'', '`', '(', '[']).len();
            let t = row.get(from..end)?;
            let bare = LINE.captures(t).map_or(t, |c| c.get(1).unwrap().as_str());
            (!bare.contains(['"', '<', '>', '|', '*', '?', ':', '│']) && Path::new(dir).join(bare).is_file()).then(|| (from, t))
        });
        if let Some((from, t)) = hit { let a = row[..from].chars().count(); out.push((a, a + t.chars().count(), t.to_string())); }
    }
    out
}
/// Where the hidden address behind a word in the terminal leads: a web page or a path.
pub fn behind(uri: &str) -> Option<String> {
    if uri.starts_with("http://") || uri.starts_with("https://") { return Some(uri.into()); }
    static AT: Lazy<Regex> = Lazy::new(|| Regex::new(r"#L(\d+).*$").unwrap());
    let p = path_of(uri).filter(|p| !p.is_empty())?;
    let p = AT.replace(&p, ":$1").into_owned();
    Some(if cfg!(windows) { p.replace('/', "\\") } else { p })
}

const OURS: &str = "relay:";
fn pack(p: &str) -> String { p.bytes().fold(String::from(OURS), |mut s, b| { if b.is_ascii_alphanumeric() { s.push(b as char) } else { s.push_str(&format!("%{b:02X}")) } s }) }
/// What a link in an answer leads to: a path, or None for a web address.
pub fn path_of(url: &str) -> Option<String> {
    let own = url.strip_prefix(OURS);
    if own.is_none() && (url.contains("://") && !url.starts_with("file://") || url.starts_with("mailto:") || url.starts_with('#')) { return None; }
    let raw = own.unwrap_or(url);
    let raw = (if cfg!(windows) { raw.strip_prefix("file:///") } else { None }).or(raw.strip_prefix("file://")).unwrap_or(raw);
    let (b, mut o, mut i) = (raw.as_bytes(), vec![], 0);
    while i < b.len() {
        match (b[i] == b'%').then(|| raw.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok()) { Some(v) => { o.push(v); i += 3; } None => { o.push(b[i]); i += 1; } }
    }
    Some(String::from_utf8_lossy(&o).into_owned())
}

/// An answer with its real paths turned into links, in `code` and in plain text. Code blocks stay as they are.
pub fn linked(md: &str, dir: &str) -> String {
    let mut out = String::with_capacity(md.len() + 64);
    let mut fence: Option<&str> = None;
    for line in md.split_inclusive('\n') {
        let t = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| t.starts_with(m));
        if mark.is_some() || fence.is_some() || line.starts_with("    ") || line.starts_with('\t') {
            if let Some(m) = mark { match fence { None => fence = Some(m), Some(f) if f == m => fence = None, _ => {} } }
            out.push_str(line);
            continue;
        }
        let mut rest = line;
        while let Some(c) = rest.chars().next() {
            let before = out.chars().next_back();
            if c == '`' {
                let n = rest.len() - rest.trim_start_matches('`').len();
                let Some(end) = rest[n..].find(&rest[..n]) else { out.push_str(rest); break };
                let (code, whole) = (rest[n..n + end].trim(), &rest[..end + 2 * n]);
                if before != Some('[') && is_path(code, dir) { out.push_str(&format!("[{whole}]({})", pack(code))); } else { out.push_str(whole); }
                rest = &rest[whole.len()..];
                continue;
            }
            // a link that is one already
            if c == ']' && rest.starts_with("](") { let e = rest.find(')').map_or(rest.len(), |e| e + 1); out.push_str(&rest[..e]); rest = &rest[e..]; continue; }
            if DRIVE.find(rest).is_some_and(|m| m.start() == 0) && !before.is_some_and(|b| b.is_alphanumeric() || b == '[') {
                if let Some(p) = on_disk(rest) {
                    let shown: String = p.chars().flat_map(|c| (c.is_ascii_punctuation().then_some('\\')).into_iter().chain([c])).collect();
                    out.push_str(&format!("[{shown}]({})", pack(p)));
                    rest = &rest[p.len()..];
                    continue;
                }
            }
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
fn is_path(t: &str, dir: &str) -> bool {
    if t.len() < 3 || t.contains(['"', '<', '>', '|', '*', '?', '\n']) || t.contains("://") || !t.contains(['\\', '/', '.']) || t.starts_with("\\\\") || t.starts_with("//") { return false; }
    let bare = LINE.captures(t).map_or(t, |c| c.get(1).unwrap().as_str());
    if Path::new(bare).is_absolute() { return Path::new(bare).exists(); }
    // "/" alone is a command such as /model
    !dir.is_empty() && !t.starts_with(['/', '\\', '~']) && bare.chars().any(char::is_alphabetic) && Path::new(dir).join(bare).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[cfg(windows)]
    #[test]
    fn paths_with_spaces() {
        let dir = std::env::temp_dir().join(format!("relay links {}", uuid::Uuid::new_v4()));
        let sub = dir.join("Trip - My Photos").join("Day 3 - Beach");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("a b (1).txt"), "").unwrap();
        std::fs::write(dir.join("x.rs"), "").unwrap();
        let (v, d) = (sub.to_str().unwrap(), dir.to_str().unwrap());
        assert_eq!(on_disk(v), Some(v));
        assert_eq!(on_disk(&format!("{v} and then more.")), Some(v));
        assert_eq!(on_disk(&format!("{v}. Next")), Some(v));
        let f = format!("{v}\\a b (1).txt");
        assert_eq!(on_disk(&format!("{f}:12, ok")), Some(format!("{f}:12").as_str()));
        assert_eq!(on_disk(&format!("{f})")), Some(f.as_str()));
        assert_eq!(on_disk("Q:\\not here\\at all"), None);
        // one row
        let row = format!("  see {v}  ok");
        assert_eq!(in_rows(["", &row, ""], 400), vec![(6, 6 + v.chars().count(), v.to_string())]);
        // cut at a space and in the middle of a word: both rows lead to the whole path
        for cut in [v.rfind(" - Beach").unwrap(), v.rfind("each").unwrap()] {
            let (a, b) = (format!("  {}", &v[..cut]), format!("  {}", v[cut..].trim_start()));
            let cols = a.chars().count();
            assert_eq!(in_rows(["", &a, &b], cols), vec![(2, cols, v.to_string())], "{cut}");
            assert_eq!(in_rows([&a, &b, ""], cols), vec![(2, b.chars().count(), v.to_string())], "{cut}");
        }
        // only its name, in the session's folder
        std::fs::write(dir.join("Blue Sky vs 2.mp4"), "").unwrap();
        assert_eq!(names_in("● File: Blue Sky vs 2.mp4", d), vec![(8, 25, "Blue Sky vs 2.mp4".to_string())]);
        assert_eq!(names_in("  ünï (Blue Sky vs 2.mp4), ok", d), vec![(7, 24, "Blue Sky vs 2.mp4".to_string())]);
        assert!(names_in("Last  Guy vs 2.mp4 and no such.mp4", d).is_empty());
        // hidden behind a word
        assert_eq!(behind("file:///G:/My%20Files/a%20b.mp4#L12").as_deref(), Some("G:\\My Files\\a b.mp4:12"));
        assert_eq!(behind("G:/My Files/a b.mp4").as_deref(), Some("G:\\My Files\\a b.mp4"));
        assert_eq!(behind("https://a.dev/x%20y").as_deref(), Some("https://a.dev/x%20y"));
        assert_eq!(behind("mailto:a@b.c"), None);
        // answers
        let l = |t: &str| linked(t, d);
        assert_eq!(l(&format!("in `{v}` now")), format!("in [`{v}`]({}) now", pack(v)));
        assert_eq!(l("see `x.rs:3` and `no.rs`, `and/or`, `/model`"), format!("see [`x.rs:3`]({}) and `no.rs`, `and/or`, `/model`", pack("x.rs:3")));
        assert!(l(&format!("open {v}.")).ends_with(&format!("]({}).", pack(v))));
        for same in [format!("```\n{v}\n```\n"), format!("[x]({}) `a``", d.replace(' ', "%20")), "plain **bold** ünï `code`".to_string()] { assert_eq!(l(&same), same); }
        assert_eq!(path_of(&pack(v)).as_deref(), Some(v));
        assert_eq!(path_of("https://a.dev/x"), None);
        assert_eq!(path_of("src/a%20b.rs").as_deref(), Some("src/a b.rs"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
