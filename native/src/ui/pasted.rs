//! Long pasted text: a small card in the message box and in the chat instead of a wall of text.
use super::theme::{self, Heading as _};
use gpui::*;
use once_cell::sync::Lazy;

/// Marks an attachment that is text and not the path of a file.
const MARK: char = '\u{1}';
pub fn clipboard(cx: &mut App) -> Option<ClipboardItem> {
    // tests don't touch the real one
    #[cfg(feature = "testing")]
    if let Some(t) = CLIP.with_borrow(|c| c.clone()) { return Some(ClipboardItem::new_string(t)); }
    cx.read_from_clipboard()
}
#[cfg(feature = "testing")]
thread_local! { pub static CLIP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) }; }
pub fn is_long(t: &str) -> bool { t.chars().count() >= 800 || t.trim_end().matches('\n').count() >= 5 }
pub fn attachment(t: &str) -> String { format!("{MARK}{}", t.replace("\r\n", "\n")) }
pub fn text_of(attachment: &str) -> Option<&str> { attachment.strip_prefix(MARK) }

/// A saved message: what was written, and the long texts pasted into it. Claude keeps those between tags of their own.
pub fn split(raw: &str) -> (String, Vec<SharedString>) {
    const OPEN: &str = "<pasted_content id=\"";
    let (mut out, mut found, mut rest) = (String::new(), vec![], raw);
    while let Some(i) = rest.find(OPEN) {
        let after = &rest[i + OPEN.len()..];
        let whole = after.split_once("\">").and_then(|(id, body)| body.split_once(&format!("</pasted_content id=\"{id}\">")));
        let Some((text, next)) = whole else { break };
        let text = text.trim_matches('\n');
        out.push_str(&rest[..i]);
        if is_long(text) { found.push(text.to_string().into()); } else { out.push_str(text); }
        rest = next;
    }
    out.push_str(rest);
    if !found.is_empty() { static GAP: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r"\n[ \t]*\n\s*\n[ \t]*").unwrap()); out = GAP.replace_all(&out, "\n\n").trim().to_string(); }
    (out, found)
}

/// Claude's box shows a paste as "[Pasted text #1 +5 lines]". Gives back what was written around those and the texts themselves,
/// found among the latest `known` pastes. `None` when one is not known, or there is a picture.
pub fn resolve(draft: &str, known: &[String]) -> Option<(String, Vec<String>)> {
    static LABEL: Lazy<regex::Regex> = Lazy::new(|| regex::Regex::new(r" ?\[Pasted text #\d+(?: \+(\d+) lines?)?\] ?").unwrap());
    if draft.contains("[Image") || draft.contains("Truncated text #") { return None; }
    let (mut left, mut found): (Vec<&String>, _) = (known.iter().collect(), vec![]);
    let labels: Vec<_> = LABEL.captures_iter(draft).map(|c| c.get(1).and_then(|n| n.as_str().parse::<usize>().ok()).unwrap_or(0)).collect();
    if labels.is_empty() { return Some((draft.into(), found)); }
    for n in labels.into_iter().rev() {
        let breaks = |t: &str| t.replace("\r\n", "\n").matches('\n').count();
        let i = left.iter().rposition(|t| breaks(t) == n).or_else(|| left.iter().rposition(|t| breaks(t) + 1 == n))?;
        found.insert(0, attachment(left.remove(i)));
    }
    Some((LABEL.replace_all(draft, " ").trim_start().to_string(), found))
}

/// What you wrote yourself, in parts so small that Claude doesn't take it for pasted text.
pub fn parts(body: &str) -> Vec<String> {
    let mut v = vec![];
    for (i, l) in body.split('\n').enumerate() {
        let l: Vec<char> = if i > 0 { std::iter::once('\n').chain(l.chars()).collect() } else { l.chars().collect() };
        v.extend(l.chunks(500).map(|c| c.iter().collect::<String>()));
    }
    v
}

fn count(t: &str) -> String { let n = t.trim_end().matches('\n').count() + 1; if n == 1 { format!("{} characters", t.chars().count()) } else { format!("{n} lines") } }
/// The card: how it begins, and how long it is.
pub fn card(id: impl Into<ElementId>, text: &str) -> Stateful<Div> {
    let start: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).map(|l| l.chars().take(70).collect()).collect();
    div().id(id).flex_none().w(px(190.)).h(px(84.)).px(px(10.)).py(px(8.)).flex().flex_col().justify_between().overflow_hidden().rounded(px(5.)).bg(theme::plate2()).border_1().border_color(theme::line2()).cursor_pointer().hover(|s| s.bg(theme::plate3()))
        .child(div().flex_none().h(px(45.)).overflow_hidden().text_size(px(12.)).line_height(px(15.)).text_color(theme::t3()).children(start.into_iter().map(|l| div().w_full().truncate().child(l))))
        .child(div().flex_none().line_height(px(16.)).flex().items_center().gap(px(7.)).child(div().label(px(12.)).text_color(theme::t1()).child(theme::up("Pasted"))).child(div().text_size(px(12.)).text_color(theme::t4()).child(count(text))))
}

/// The whole text on top of everything. `shut` closes it.
pub struct Open { pub text: SharedString, lines: std::rc::Rc<Vec<SharedString>> }
impl Open {
    pub fn new(text: SharedString) -> Self {
        let mut lines = vec![];
        for l in text.lines() {
            let mut l: Vec<char> = l.replace('\t', "    ").chars().collect();
            while l.len() > 104 { let at = l[..104].iter().rposition(|c| *c == ' ').filter(|i| *i > 40).map_or(104, |i| i + 1); lines.push(l.drain(..at).collect::<String>().into()); }
            lines.push(l.into_iter().collect::<String>().into());
        }
        Self { text, lines: lines.into() }
    }
    pub fn view(&self, shut: impl Fn(&mut Window, &mut App) + Clone + 'static) -> AnyElement {
        let (lines, text, shut2) = (self.lines.clone(), self.text.clone(), shut.clone());
        let button = |id: &'static str, icon: &'static str| div().id(id).size(px(30.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(svg().path(icon).size(px(14.)).text_color(theme::t2()));
        div().id("reading").absolute().inset_0().occlude().bg(hsla(0., 0., 0., 0.7)).flex().items_center().justify_center().p(px(40.)).on_click(move |_, window, cx| shut(window, cx))
            .child(div().id("text").w(px(880.)).max_w_full().h_full().flex().flex_col().rounded(px(6.)).bg(theme::plate()).border_1().border_color(theme::line2()).on_click(|_, _, cx| cx.stop_propagation())
                .child(div().flex_none().h(px(50.)).pl(px(18.)).pr(px(10.)).flex().items_center().gap(px(10.)).border_b_1().border_color(theme::line())
                    .child(div().heading(px(20.)).text_color(theme::t1()).child(theme::up("Pasted text"))).child(div().flex_1().text_size(px(14.)).text_color(theme::t4()).child(count(&self.text)))
                    .child(button("copy", "ui/copy.svg").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))))
                    .child(button("shut", "ui/x.svg").on_click(move |_, window, cx| shut2(window, cx))))
                .child(uniform_list("lines", lines.len(), move |r, _, _| r.map(|i| div().h(px(20.)).px(px(18.)).whitespace_nowrap().font_family(theme::MONO).text_size(px(13.)).text_color(theme::t2()).child(lines[i].clone())).collect::<Vec<_>>()).flex_1().min_h_0().my(px(10.))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn saved_pastes() {
        let long = "line\n".repeat(9);
        let raw = format!("look at\n\n<pasted_content id=\"a1\">\n{long}\n</pasted_content id=\"a1\">\n\n and fix <pasted_content id=\"a1\">\nshort\n</pasted_content id=\"a1\">");
        let (t, p) = split(&raw);
        assert_eq!((t.as_str(), p.len()), ("look at\n\nand fix short", 1));
        assert_eq!(p[0], long.trim_end());
        assert_eq!(split("a <pasted_content id=\"x\"> b"), ("a <pasted_content id=\"x\"> b".into(), vec![]));
    }
    #[test]
    fn pastes_in_the_terminal() {
        let known = vec!["a\nb\nc".to_string(), "1\n2\n3".into(), "x".repeat(900)];
        let r = |d: &str| resolve(d, &known);
        assert_eq!(r("plain  text"), Some(("plain  text".into(), vec![])));
        assert_eq!(r("see [Pasted text #1 +2 lines] and [Pasted text #2 +2 lines] ok"), Some(("see and ok".into(), vec![attachment(&known[0]), attachment(&known[1])])));
        assert_eq!(r("[Pasted text #3]").unwrap().1, vec![attachment(&known[2])]);
        assert!(r("[Pasted text #4 +70 lines]").is_none() && r("hi [Image #1]").is_none());
    }
    #[test]
    fn own_words_in_parts() {
        let b = format!("one\n\ntwo {}\nthree", "ü".repeat(700));
        let p = parts(&b);
        assert_eq!(p.concat(), b);
        assert!(p.iter().all(|x| x.chars().count() <= 500 && x.matches('\n').count() < 2));
    }
}
