//! Claude's own editing keys (Ctrl+U, Alt+B ...) in the message box, and its text editor (Ctrl+G).
use gpui::Modifiers;
use std::ops::Range;

#[derive(Debug, PartialEq)]
pub enum Edit { Move(usize), Kill(Range<usize>) }

/// What `k` does with the cursor at `at`; `None`: it is not one of these keys.
pub fn edit(k: &str, m: &Modifiers, t: &str, at: usize) -> Option<Edit> {
    if m.shift || m.platform || m.control == m.alt { return None; }
    let start = t[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = t[at..].find('\n').map_or(t.len(), |i| at + i);
    // the end of the word at or after the cursor, and the start of the one at or before it
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let fwd = || { let rest = &t[at..]; let a = rest.find(word).unwrap_or(rest.len()); at + a + rest[a..].find(|c| !word(c)).unwrap_or(rest.len() - a) };
    let back = |is: &dyn Fn(char) -> bool| { let s = t[..at].trim_end_matches(|c| !is(c)); s.trim_end_matches(is).len() };
    Some(match (k, m.alt) {
        ("u", false) => Edit::Kill(if start == at { at.saturating_sub(1)..at } else { start..at }),
        ("k", false) => Edit::Kill(if end == at { at..(at + 1).min(t.len()) } else { at..end }),
        ("w", false) => Edit::Kill(back(&|c| !c.is_whitespace())..at),
        ("e", false) => Edit::Move(end),
        ("b", true) => Edit::Move(back(&word)),
        ("f", true) => Edit::Move(fwd()),
        ("d", true) => Edit::Kill(at..fwd()),
        _ => return None,
    })
}

/// The new words under Claude's box.
pub fn said(before: &[String], now: &[String]) -> Option<String> {
    let under = |s: &[String]| -> Vec<String> {
        let Some(i) = s.iter().rposition(|l| super::app::is_rule(l)) else { return vec![] };
        s[i + 1..].iter().flat_map(|l| l.split("  ").map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect::<Vec<_>>()).collect()
    };
    let old = under(before);
    // the mode line and the count of agents change on their own
    under(now).into_iter().find(|p| !old.contains(p) && p.contains(' ') && !p.contains("shift+tab") && !p.contains(" mode on") && !p.starts_with('←'))
        .map(|p| { let mut c = p.trim_start_matches(|c: char| !c.is_alphanumeric()).chars(); c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() })
}

/// Opens the text in your editor and waits until that is closed. Gives back what it became.
pub fn in_editor(text: &str) -> std::io::Result<String> {
    let file = std::env::temp_dir().join(format!("relay-message-{}.md", uuid::Uuid::new_v4()));
    std::fs::write(&file, text)?;
    let own = ["VISUAL", "EDITOR"].iter().find_map(|v| std::env::var(v).ok()).filter(|v| !v.trim().is_empty());
    let line = own.unwrap_or_else(|| if cfg!(windows) { "notepad" } else if cfg!(target_os = "macos") { "open -W -t" } else { "xdg-open" }.into());
    // the program itself may be a path with spaces
    let (exe, args) = if std::path::Path::new(&line).is_file() { (line.clone(), vec![]) } else { let mut p = line.split_whitespace().map(String::from); (p.next().unwrap_or_default(), p.collect::<Vec<_>>()) };
    let mut args = args;
    // these come back at once when they are not told to wait
    let name = std::path::Path::new(&exe).file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["code", "code-insiders", "cursor", "windsurf", "codium", "zed", "subl"].contains(&name.as_str()) && !args.iter().any(|a| a == "-w" || a == "--wait") { args.push("--wait".into()); }
    let done = start(&exe).args(args).arg(&file).status();
    let now = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    done?;
    Ok(now?.trim_start_matches('\u{feff}').replace("\r\n", "\n").trim_end_matches('\n').to_string())
}

/// On Windows "code" is a script, code.cmd: only its full name can be started.
fn start(exe: &str) -> std::process::Command {
    #[cfg(windows)]
    {
        let given = std::path::Path::new(exe);
        let script = |p: &std::path::Path| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        let found = if given.is_file() { Some(given.to_path_buf()) } else {
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).flat_map(|d| ["exe", "cmd", "bat"].map(|e| d.join(format!("{exe}.{e}")))).find(|p| p.is_file())
        };
        if let Some(p) = found {
            let mut c = std::process::Command::new(&p);
            // no black window for the script itself
            if script(&p) { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
            return c;
        }
    }
    std::process::Command::new(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[cfg(windows)]
    #[test]
    fn a_script_as_editor() {
        let dir = std::env::temp_dir().join(format!("relay editor {}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ed.cmd");
        std::fs::write(&f, "@echo off\r\necho more>>%1\r\n").unwrap();
        let file = dir.join("a b.md");
        std::fs::write(&file, "x ").unwrap();
        let t = std::time::Instant::now();
        assert!(start(f.to_str().unwrap()).arg(&file).status().unwrap().success());
        println!("took {:?}", t.elapsed());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "x more\r\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn what_claude_says() {
        let s = |under: &str| vec!["──────────────".to_string(), "❯ ".into(), "──────────────".into(), under.into(), "      /rc".into()];
        let old = s("  ⏵⏵ auto mode on (shift+tab to cycle) · ← 1 agent        ● high · /effort");
        assert_eq!(said(&old, &s("  ⏵⏵ auto mode on (shift+tab to cycle)       Thinking can't be turned off for Opus 5.6")).as_deref(), Some("Thinking can't be turned off for Opus 5.6"));
        assert_eq!(said(&old, &s("  ctrl+d again to exit       ● high · /effort")).as_deref(), Some("Ctrl+d again to exit"));
        assert_eq!(said(&old, &s("  ⏵⏵ auto mode on (shift+tab to cycle)     ● high · /effort")), None);
        assert_eq!(said(&old, &old), None);
    }
    #[test]
    fn editing_keys() {
        let t = "one two\nfix src/a.rs now";
        let c = |k, at| edit(k, &Modifiers { control: true, ..Default::default() }, t, at);
        let a = |k, at| edit(k, &Modifiers { alt: true, ..Default::default() }, t, at);
        assert_eq!(c("u", 12), Some(Edit::Kill(8..12)));
        assert_eq!(c("u", 8), Some(Edit::Kill(7..8)));
        assert_eq!(c("k", 3), Some(Edit::Kill(3..7)));
        assert_eq!(c("k", 7), Some(Edit::Kill(7..8)));
        assert_eq!(c("k", t.len()), Some(Edit::Kill(t.len()..t.len())));
        assert_eq!(c("w", 21), Some(Edit::Kill(12..21)));
        assert_eq!(c("e", 1), Some(Edit::Move(7)));
        assert_eq!(a("b", 20), Some(Edit::Move(18)));
        assert_eq!(a("b", 0), Some(Edit::Move(0)));
        assert_eq!(a("f", 3), Some(Edit::Move(7)));
        assert_eq!(a("d", 7), Some(Edit::Kill(7..11)));
        assert_eq!(c("q", 3), None);
        assert_eq!(edit("e", &Modifiers { alt: true, control: true, ..Default::default() }, t, 1), None);
    }
}
