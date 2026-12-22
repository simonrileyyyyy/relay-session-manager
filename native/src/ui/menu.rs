// Relay's own right-click menu. Any element gets one with `.context_menu(..)`; the window draws the open one.
use super::theme;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

type Run = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
#[derive(Clone)]
pub struct PopupMenuItem { label: SharedString, icon: &'static str, danger: bool, run: Option<Run> }
impl PopupMenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self { let label = label.into(); Self { icon: icon_of(&label), label, danger: false, run: None } }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self { self.run = Some(Rc::new(f)); self }
    pub fn icon(mut self, icon: &'static str) -> Self { self.icon = icon; self }
    pub fn danger(mut self) -> Self { self.danger = true; self }
}
/// The same action has the same picture everywhere.
fn icon_of(label: &str) -> &'static str {
    let l = label.to_lowercase();
    [("stop", "stop"), ("restart", "restart"), ("rename", "edit"), ("unpin", "pinOn"), ("pin", "pin"), ("archive", "archive"), ("show in", "open"), ("open folder", "open"), ("open link", "link"), ("open in", "open"), ("open", "file"),
     ("copy", "copy"), ("paste", "plan"), ("delete", "trash"), ("move to recycle", "trash"), ("new file", "newfile"), ("new folder", "newfolder"), ("new session", "agent"), ("new", "plusS")]
        .iter().find(|x| l.starts_with(x.0)).map_or("dot", |x| x.1)
}
#[derive(Default, Clone)]
pub struct PopupMenu { items: Vec<Option<PopupMenuItem>> }
impl PopupMenu {
    pub fn item(mut self, i: PopupMenuItem) -> Self { self.items.push(Some(i)); self }
    pub fn separator(mut self) -> Self { if self.items.last().is_some_and(|l| l.is_some()) { self.items.push(None); } self }
}

struct Open { at: Point<Pixels>, row: Option<Bounds<Pixels>>, items: Vec<Option<PopupMenuItem>>, sel: Option<usize>, n: u32, back: Option<FocusHandle>, focus: FocusHandle }
#[derive(Default)]
struct Current(Option<Open>, u32);
impl Global for Current {}

/// `row`: the menu lines up under it, exactly as wide. Without one it opens at the pointer.
pub fn open(m: PopupMenu, at: Point<Pixels>, row: Option<Bounds<Pixels>>, window: &mut Window, cx: &mut App) {
    let mut items = m.items;
    if items.last().is_some_and(|l| l.is_none()) { items.pop(); }
    if items.is_empty() { return; }
    let (focus, back) = (cx.focus_handle(), window.focused(cx));
    window.focus(&focus, cx);
    let c = cx.default_global::<Current>();
    c.1 += 1;
    c.0 = Some(Open { at, row, items, sel: None, n: c.1, back, focus });
    window.refresh();
}
fn close(window: &mut Window, cx: &mut App) {
    if let Some(o) = cx.default_global::<Current>().0.take() { if let Some(b) = o.back { window.focus(&b, cx); } }
    window.refresh();
}
fn pick(i: usize, e: &ClickEvent, window: &mut Window, cx: &mut App) {
    let run = cx.default_global::<Current>().0.as_ref().and_then(|o| o.items.get(i).cloned().flatten()).and_then(|i| i.run);
    close(window, cx);
    if let Some(r) = run { r(e, window, cx); }
}
/// The next thing to pick from `from`, past the lines between groups.
fn step(items: &[Option<PopupMenuItem>], from: Option<usize>, down: bool) -> Option<usize> {
    let at: Vec<usize> = items.iter().enumerate().filter(|i| i.1.is_some()).map(|i| i.0).collect();
    let now = from.and_then(|f| at.iter().position(|a| *a == f));
    let k = match (now, down) { (None, true) => 0, (None, false) => at.len().checked_sub(1)?, (Some(n), true) => (n + 1) % at.len(), (Some(n), false) => (n + at.len() - 1) % at.len() };
    at.get(k).copied()
}

const ITEM: f32 = 36.;
const LINE: f32 = 9.;
/// Drawn last by the window, over everything.
pub fn layer(window: &Window, cx: &App) -> Option<AnyElement> {
    let o = cx.try_global::<Current>()?.0.as_ref()?;
    let view = window.viewport_size();
    let w = o.row.map_or(px(230.), |r| r.size.width.max(px(210.)));
    let h = px(10. + o.items.iter().map(|i| if i.is_some() { ITEM } else { LINE }).sum::<f32>());
    // under what it belongs to, or above it when there is no room
    let (x, top, bottom) = match o.row { Some(r) => (r.origin.x, r.bottom() + px(6.), r.origin.y - px(6.)), None => (o.at.x, o.at.y, o.at.y) };
    let y = if top + h > view.height - px(8.) && bottom - h > px(8.) { bottom - h } else { top.min(view.height - h - px(8.)).max(px(8.)) };
    let x = x.min(view.width - w - px(8.)).max(px(8.));
    let focus = o.focus.clone();
    let sel = o.sel;
    let list = o.items.iter().enumerate().map(|(i, it)| match it {
        None => div().h(px(LINE)).px(px(6.)).flex().items_center().child(div().h(px(1.)).w_full().bg(theme::line2())).into_any_element(),
        Some(it) => {
            let c = if it.danger { rgb(0xff6a5c).into() } else { theme::t1() };
            div().id(("menu", i)).h(px(ITEM)).px(px(12.)).flex().items_center().gap(px(11.)).rounded(px(4.)).cursor_pointer().text_size(px(15.)).font_weight(FontWeight::MEDIUM).text_color(c)
                .when(sel == Some(i), |d| d.bg(theme::plate3())).hover(|s| s.bg(if it.danger { theme::danger().opacity(0.12) } else { theme::plate3() }))
                .child(svg().path(SharedString::from(format!("ui/{}.svg", it.icon))).size(px(16.)).flex_none().text_color(if it.danger { c } else { theme::t3() }))
                .child(div().flex_1().min_w_0().truncate().child(it.label.clone()))
                .on_click(move |e, window, cx| pick(i, e, window, cx)).into_any_element()
        }
    });
    let shadow = BoxShadow::new(px(0.), px(10.), hsla(0., 0., 0., if theme::is_light() { 0.14 } else { 0.5 })).blur_radius(px(30.));
    Some(deferred(div().absolute().inset_0().occlude()
        .on_mouse_down(MouseButton::Left, |_, window, cx| close(window, cx)).on_mouse_down(MouseButton::Right, |_, window, cx| close(window, cx))
        .child(div().absolute().left(x).top(y).w(w).p(px(5.)).rounded(px(6.)).bg(theme::plate2()).border_1().border_color(theme::line2()).shadow(vec![shadow]).occlude().track_focus(&focus)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(|e, window, cx| {
                cx.stop_propagation();
                match e.keystroke.key.as_str() {
                    "escape" => close(window, cx),
                    k @ ("down" | "up") => { if let Some(o) = cx.default_global::<Current>().0.as_mut() { o.sel = step(&o.items, o.sel, k == "down"); } window.refresh(); }
                    "enter" => if let Some(i) = cx.default_global::<Current>().0.as_ref().and_then(|o| o.sel) { pick(i, &ClickEvent::default(), window, cx); },
                    _ => {}
                }
            })
            .children(list)
            .with_animation(("menu-in", o.n), Animation::new(Duration::from_millis(140)), move |d, t| { let t = super::app::glide(t); d.opacity(t).top(y - px(4. * (1. - t))) }))).with_priority(10).into_any_element())
}

pub trait ContextMenuExt: InteractiveElement + ParentElement + Styled + Sized {
    /// At the pointer.
    fn context_menu(self, f: impl Fn(PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static) -> Self {
        self.on_mouse_down(MouseButton::Right, move |e, window, cx| { cx.stop_propagation(); let m = f(PopupMenu::default(), window, cx); open(m, e.position, None, window, cx); })
    }
    /// Under this element, as wide as it is. The cell keeps where it is, for a button that opens the same menu.
    fn row_menu(self, place: Rc<Cell<Bounds<Pixels>>>, f: impl Fn(PopupMenu, &mut Window, &mut App) -> PopupMenu + 'static) -> Self {
        let p = place.clone();
        self.relative().child(canvas(move |b, _, _| p.set(b), |_, _, _, _| {}).absolute().inset_0())
            .on_mouse_down(MouseButton::Right, move |e, window, cx| { cx.stop_propagation(); let m = f(PopupMenu::default(), window, cx); open(m, e.position, Some(place.get()), window, cx); })
    }
}
impl<E: InteractiveElement + ParentElement + Styled> ContextMenuExt for E {}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn keys_skip_the_lines() {
        let m = PopupMenu::default().item(PopupMenuItem::new("Rename")).separator().separator().item(PopupMenuItem::new("Delete session").danger());
        assert_eq!(m.items.len(), 3);
        assert_eq!((step(&m.items, None, true), step(&m.items, Some(0), true), step(&m.items, Some(0), false), step(&m.items, Some(2), true)), (Some(0), Some(2), Some(2), Some(0)));
        assert_eq!((icon_of("Unpin"), icon_of("Pin"), icon_of("Delete session"), icon_of("Copy path")), ("pinOn", "pin", "trash", "copy"));
    }
}
