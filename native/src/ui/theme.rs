// Relay's colours and type, from sm-shell.css.
use gpui::{font, hsla, px, rgb, App, Font, FontStyle, FontWeight, Hsla, Pixels, SharedString, Styled};
use gpui_component::{Theme, ThemeMode};

/// What Settings > Look chose. Read on every frame, written only by `set`.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Pal { void: u32, plate: u32, plate2: u32, plate3: u32, inset: u32, paper: u32, ink: u32, accent: u32, on_accent: u32, light: bool, soft: bool, bold: bool, size: f32 }
static PAL: parking_lot::RwLock<Pal> = parking_lot::RwLock::new(DARK);
static FONT: parking_lot::RwLock<Option<SharedString>> = parking_lot::RwLock::new(None);
const DARK: Pal = Pal { void: 0x0b0c0e, plate: 0x131417, plate2: 0x1a1b1f, plate3: 0x222328, inset: 0x08090a, paper: 0xf1f2ea, ink: 0x0b0d05, accent: 0xb4f02a, on_accent: 0x0b0d05, light: false, soft: false, bold: true, size: 16. };
pub const ACCENTS: &[(&str, &str, u32)] = &[("lime", "Lime", 0xb4f02a), ("ember", "Ember", 0xff8a3d), ("ice", "Ice", 0x5cc8ff), ("violet", "Violet", 0xa98bff), ("rose", "Rose", 0xff6b9a), ("mono", "Mono", 0xe9e9e4)];

fn lum(c: u32) -> f32 {
    let f = |v: u32| { let v = (v & 255) as f32 / 255.; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
    0.2126 * f(c >> 16) + 0.7152 * f(c >> 8) + 0.0722 * f(c)
}
fn each(c: u32, f: impl Fn(f32) -> f32) -> u32 { [16, 8, 0].iter().fold(0, |o, s| o | (f((c >> s & 255) as f32).round().clamp(0., 255.) as u32) << s) }
/// "#b4f02a" or "b4f02a"
pub fn hex(s: &str) -> Option<u32> { let s = s.trim().trim_start_matches('#'); (s.len() == 6 && s.is_ascii()).then(|| u32::from_str_radix(s, 16).ok()).flatten() }
fn palette(look: &serde_json::Value, system_light: bool) -> Pal {
    let g = |k: &str| look[k].as_str().unwrap_or("");
    let light = g("mode") == "light" || g("mode") == "system" && system_light;
    let mut p = match g("mode") {
        "dgrey" => Pal { void: 0x17191c, plate: 0x1f2124, plate2: 0x27292d, plate3: 0x303237, inset: 0x131417, ..DARK },
        "grey" => Pal { void: 0x26282c, plate: 0x2e3035, plate2: 0x36383e, plate3: 0x404249, inset: 0x212226, soft: true, ..DARK },
        _ if light => Pal { void: 0xf3f3f0, plate: 0xfbfbf9, plate2: 0xebebe7, plate3: 0xe0e0db, inset: 0xe8e8e4, paper: 0x1c1e22, ink: 0xffffff, light: true, ..DARK },
        _ => DARK,
    };
    let mut a = match g("theme") {
        // a colour too dark to read on the dark window is lifted until it does
        "custom" => { let mut c = hex(g("themeColor")).unwrap_or(DARK.accent); for _ in 0..20 { if lum(c) >= 0.28 { break; } c = each(c, |v| v + (255. - v) * 0.12); } c }
        t => ACCENTS.iter().find(|x| x.0 == t).map_or(DARK.accent, |x| x.2),
    };
    if light { for _ in 0..40 { if lum(a) <= 0.16 { break; } a = each(a, |v| v * 0.93); } p.on_accent = 0xffffff; }
    p.accent = a;
    p.bold = !matches!(g("font"), "clean" | "hand" | "custom");
    p.size = match g("size") { "s" => 15., "l" => 18., _ => 16. };
    p
}
pub fn set(look: &serde_json::Value, cx: &mut App) {
    let light = matches!(cx.window_appearance(), gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight);
    *PAL.write() = palette(look, light);
    *FONT.write() = match look["font"].as_str() {
        Some("hand") => Some(HAND.into()),
        Some("custom") => look["fontName"].as_str().filter(|f| !f.is_empty()).map(|f| f.to_string().into()),
        _ => None,
    };
    apply(cx);
    cx.refresh_windows();
}
fn pal() -> Pal { *PAL.read() }
fn fg(a: f32) -> Hsla { if pal().light { let mut c: Hsla = rgb(0x16181c).into(); c.a = a; c } else { hsla(0., 0., 1., a) } }

pub fn void() -> Hsla { rgb(pal().void).into() }
pub fn plate() -> Hsla { rgb(pal().plate).into() }
pub fn plate2() -> Hsla { rgb(pal().plate2).into() }
pub fn plate3() -> Hsla { rgb(pal().plate3).into() }
pub fn inset() -> Hsla { rgb(pal().inset).into() }
pub fn paper() -> Hsla { rgb(pal().paper).into() }
pub fn ink() -> Hsla { rgb(pal().ink).into() }
pub fn accent() -> Hsla { rgb(pal().accent).into() }
pub fn on_accent() -> Hsla { rgb(pal().on_accent).into() }
pub fn danger() -> Hsla { rgb(0xff4b3e).into() }
pub fn line() -> Hsla { fg(if pal().light || pal().soft { 0.09 } else { 0.07 }) }
pub fn line2() -> Hsla { fg(if pal().light { 0.14 } else if pal().soft { 0.15 } else { 0.12 }) }
pub fn t1() -> Hsla { fg(1.) }
pub fn t2() -> Hsla { fg(0.8) }
pub fn t3() -> Hsla { fg(0.56) }
pub fn t4() -> Hsla { fg(0.38) }
pub fn is_light() -> bool { pal().light }
/// Chat text size.
pub fn chat_size() -> Pixels { px(pal().size) }

/// The reading font: Barlow, or the one picked in Settings.
pub fn body() -> SharedString { FONT.read().clone().unwrap_or_else(|| "Barlow".into()) }
/// Barlow Condensed under its own name: Windows reads "Condensed" as a width and would never find it.
pub const COND: &str = "Relay Display";
/// The handwriting look. It comes with Windows and macOS and may not be shipped with an app, so it is only used where it is installed.
pub const HAND: &str = "Comic Sans MS";
pub const MONO: &str = "Cascadia Mono";

pub fn mono() -> Font { font(MONO) }

/// Headings, labels and tabs: condensed, heavy, slanted, upper case (callers upper-case the text).
pub trait Heading: Styled + Sized {
    fn heading(self, size: Pixels) -> Self {
        // the calm look: the reading font, upright
        if !pal().bold { return self.font_family(body()).font_weight(FontWeight::SEMIBOLD).text_size(size * 0.84).line_height(size * 1.1); }
        let mut s = self.font_family(COND).font_weight(FontWeight::BLACK).text_size(size).line_height(size * 1.1);
        s.text_style().font_style = Some(FontStyle::Italic);
        s
    }
    fn label(self, size: Pixels) -> Self { let s = self.heading(size); if pal().bold { s.font_weight(FontWeight::EXTRA_BOLD) } else { s.font_weight(FontWeight::MEDIUM) } }
}
impl<T: Styled> Heading for T {}
/// The font and size `label` ends up with, for measuring.
pub fn label_font(size: f32) -> (Font, Pixels) {
    if !pal().bold { let mut f = font(body()); f.weight = FontWeight::MEDIUM; return (f, px(size * 0.84)); }
    let mut f = font(COND); f.weight = FontWeight::EXTRA_BOLD; f.style = FontStyle::Italic; (f, px(size))
}
pub fn up(s: &str) -> SharedString { if pal().bold { s.to_uppercase().into() } else { s.to_string().into() } }

/// The component library's own widgets (inputs, menus, Markdown) in Relay's colours.
pub fn apply(cx: &mut App) {
    Theme::change(if is_light() { ThemeMode::Light } else { ThemeMode::Dark }, None, cx);
    let t = Theme::global_mut(cx);
    t.font_family = body();
    t.mono_font_family = MONO.into();
    t.font_size = chat_size();
    t.mono_font_size = px(13.);
    t.radius = px(5.);
    t.background = void();
    t.foreground = t2();
    t.border = line2();
    t.input = line2();
    t.ring = fg(0.2);
    t.caret = t1();
    t.muted = plate();
    t.muted_foreground = t3();
    t.popover = plate2();
    t.popover_foreground = t2();
    t.accent = plate3();
    t.accent_foreground = t1();
    t.primary = paper();
    t.primary_hover = t1();
    t.primary_active = t2();
    t.primary_foreground = ink();
    t.link = accent();
    t.link_hover = accent();
    t.link_active = accent();
    t.selection = { let mut c = accent(); c.a = 0.27; c };
    t.table = void();
    t.table_head = plate();
    t.table_head_foreground = t2();
    t.table_row_border = line();
    t.scrollbar = hsla(0., 0., 0., 0.);
    t.scrollbar_thumb = fg(0.14);
    t.scrollbar_thumb_hover = fg(0.26);
}

/// Markdown in the chat: code on the inset plate, coloured for a dark screen.
pub fn markdown() -> gpui_component::text::TextViewStyle {
    let mut code = gpui::StyleRefinement::default();
    code = code.bg(inset()).border_1().border_color(line());
    let mut s = gpui_component::text::TextViewStyle::default().code_block(code);
    s.highlight_theme = gpui_component::highlighter::HighlightTheme::default_dark();
    if is_light() { s.highlight_theme = gpui_component::highlighter::HighlightTheme::default_light(); }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    use serde_json::json;
    #[test]
    fn looks() {
        assert_eq!(palette(&json!({}), true), DARK);
        let l = palette(&json!({ "mode": "light" }), false);
        assert!(l.light && lum(l.accent) <= 0.17, "lime is darkened on a light window");
        assert!(palette(&json!({ "mode": "system" }), true).light && !palette(&json!({ "mode": "system" }), false).light);
        assert!(lum(palette(&json!({ "theme": "custom", "themeColor": "#101040" }), false).accent) >= 0.28);
        assert_eq!(palette(&json!({ "theme": "ice" }), false).accent, 0x5cc8ff);
        assert_eq!((hex("#FF0010"), hex("zz"), hex("€€")), (Some(0xff0010), None, None));
        assert!(!palette(&json!({ "font": "clean" }), false).bold);
        assert!(!palette(&json!({ "font": "hand" }), false).bold);
    }
}
