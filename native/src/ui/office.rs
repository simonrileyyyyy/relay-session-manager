// The text of Word, Excel and PowerPoint files, for the Code view. Layout and pictures are left out.
use std::io::{Read, Seek};

#[derive(Debug, PartialEq, Clone)]
pub enum Block { Head(String), Para(String), Row(Vec<String>) }
const MOST: usize = 3000; // blocks shown

pub fn is_office(p: &str) -> bool { matches!(p.rsplit('.').next().unwrap_or("").to_lowercase().as_str(), "docx" | "xlsx" | "xlsm" | "pptx") }

fn part<R: Read + Seek>(z: &mut zip::ZipArchive<R>, name: &str) -> Option<String> {
    let mut s = String::new();
    // a limit, so a file made to unpack endlessly can't fill the memory
    z.by_name(name).ok()?.take(64 << 20).read_to_string(&mut s).ok()?;
    Some(s)
}
fn is(n: &roxmltree::Node, name: &str) -> bool { n.is_element() && n.tag_name().name() == name }
fn attr<'a>(n: &roxmltree::Node<'a, 'a>, name: &str) -> &'a str { n.attributes().find(|a| a.name() == name).map(|a| a.value()).unwrap_or("") }
fn text(n: roxmltree::Node) -> String {
    let mut s = String::new();
    for d in n.descendants() {
        if is(&d, "t") { s.push_str(d.text().unwrap_or("")); } else if is(&d, "tab") && d.parent().is_some_and(|p| is(&p, "r")) { s.push('\t'); } else if is(&d, "br") { s.push('\n'); }
    }
    s
}
fn word(n: roxmltree::Node, out: &mut Vec<Block>) {
    for c in n.children() {
        if is(&c, "p") {
            let t = text(c);
            if t.trim().is_empty() { continue; }
            let style = c.descendants().find(|d| is(d, "pStyle")).map(|d| attr(&d, "val").to_lowercase()).unwrap_or_default();
            out.push(if style.starts_with("heading") || style == "title" { Block::Head(t) } else { Block::Para(t) });
        } else if is(&c, "tbl") {
            for r in c.children().filter(|r| is(r, "tr")) { out.push(Block::Row(r.children().filter(|t| is(t, "tc")).map(|t| t.children().filter(|p| is(p, "p")).map(text).collect::<Vec<_>>().join("\n")).collect())); }
        } else if c.is_element() { word(c, out); }
    }
}
/// "C7" → 2
fn column(cell: &str) -> usize { cell.bytes().take_while(|b| b.is_ascii_alphabetic()).fold(0usize, |n, b| n.saturating_mul(26).saturating_add((b.to_ascii_uppercase() - b'A') as usize + 1)).saturating_sub(1) }

pub fn read<R: Read + Seek>(r: R, ext: &str) -> Result<Vec<Block>, String> {
    let mut z = zip::ZipArchive::new(r).map_err(|e| e.to_string())?;
    let mut out = vec![];
    let bad = |e: roxmltree::Error| e.to_string();
    match ext {
        "docx" => {
            let x = part(&mut z, "word/document.xml").ok_or("This Word file has no text in it")?;
            word(roxmltree::Document::parse(&x).map_err(bad)?.root_element(), &mut out);
        }
        "pptx" => {
            for n in 1.. {
                let Some(x) = part(&mut z, &format!("ppt/slides/slide{n}.xml")) else { break };
                out.push(Block::Head(format!("Slide {n}")));
                let d = roxmltree::Document::parse(&x).map_err(bad)?;
                out.extend(d.descendants().filter(|p| is(p, "p")).map(text).filter(|t| !t.trim().is_empty()).map(Block::Para));
            }
        }
        _ => {
            let shared: Vec<String> = match part(&mut z, "xl/sharedStrings.xml") { Some(x) => roxmltree::Document::parse(&x).map_err(bad)?.descendants().filter(|n| is(n, "si")).map(text).collect(), None => vec![] };
            let names: Vec<String> = match part(&mut z, "xl/workbook.xml") { Some(x) => roxmltree::Document::parse(&x).map_err(bad)?.descendants().filter(|n| is(n, "sheet")).map(|n| attr(&n, "name").to_string()).collect(), None => vec![] };
            for n in 1.. {
                let Some(x) = part(&mut z, &format!("xl/worksheets/sheet{n}.xml")) else { break };
                out.push(Block::Head(names.get(n - 1).cloned().unwrap_or(format!("Sheet {n}"))));
                let d = roxmltree::Document::parse(&x).map_err(bad)?;
                for r in d.descendants().filter(|r| is(r, "row")) {
                    let mut row: Vec<String> = vec![];
                    for c in r.children().filter(|c| is(c, "c")) {
                        let raw = c.children().find(|v| is(v, "v")).and_then(|v| v.text()).unwrap_or("");
                        let v = match attr(&c, "t") { "s" => raw.parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().unwrap_or_default(), "inlineStr" => text(c), "b" => if raw == "1" { "TRUE".into() } else { "FALSE".into() }, _ => raw.to_string() };
                        let at = if attr(&c, "r").is_empty() { row.len() } else { column(attr(&c, "r")) };
                        if at >= 60 { break; }
                        if row.len() <= at { row.resize(at + 1, String::new()); }
                        row[at] = v;
                    }
                    if row.iter().any(|v| !v.is_empty()) { out.push(Block::Row(row)); }
                    if out.len() >= MOST { break; }
                }
            }
        }
    }
    out.truncate(MOST);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    use std::io::{Cursor, Write};
    fn file(parts: &[(&str, &str)]) -> Cursor<Vec<u8>> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (n, x) in parts { z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap(); z.write_all(x.as_bytes()).unwrap(); }
        z.finish().unwrap()
    }
    #[test]
    fn word_excel_powerpoint() {
        let d = file(&[("word/document.xml", r#"<w:document xmlns:w="w"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plan</w:t></w:r></w:p><w:p><w:r><w:t>a </w:t></w:r><w:r><w:t>b</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>y</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#)]);
        assert_eq!(read(d, "docx").unwrap(), vec![Block::Head("Plan".into()), Block::Para("a b".into()), Block::Row(vec!["x".into(), "y".into()])]);
        let x = file(&[("xl/sharedStrings.xml", "<sst><si><t>Name</t></si></sst>"), ("xl/workbook.xml", r#"<workbook><sheets><sheet name="Costs"/></sheets></workbook>"#), ("xl/worksheets/sheet1.xml", r#"<worksheet><sheetData><row><c r="A1" t="s"><v>0</v></c><c r="C1"><v>5</v></c></row></sheetData></worksheet>"#)]);
        assert_eq!(read(x, "xlsx").unwrap(), vec![Block::Head("Costs".into()), Block::Row(vec!["Name".into(), "".into(), "5".into()])]);
        let p = file(&[("ppt/slides/slide1.xml", r#"<p:sld xmlns:p="p" xmlns:a="a"><a:p><a:r><a:t>Hi</a:t></a:r></a:p></p:sld>"#)]);
        assert_eq!(read(p, "pptx").unwrap(), vec![Block::Head("Slide 1".into()), Block::Para("Hi".into())]);
        assert!(read(Cursor::new(b"no".to_vec()), "docx").is_err());
        assert_eq!(column("AB3"), 27);
    }
}
