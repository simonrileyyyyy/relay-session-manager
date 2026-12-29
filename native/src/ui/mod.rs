// The interface. app.rs is the window (sidebar, header, sessions), chat.rs one session's
// conversation, terminal.rs its terminal, theme.rs the look.
mod app;
pub use app::{relay_runs, title_of};
mod assets;
mod bricks;
mod tiles;
mod card;
mod chat;
mod crew;
mod files;
mod keys;
mod kit;
mod links;
mod menu;
mod office;
mod pages;
mod peek;
mod panel; mod pasted;
mod player;
mod projects;
mod rewind;
mod terminal;
#[cfg(feature = "testing")]
mod testing;
mod theme;
mod trail;

use gpui::*;

actions!(relay, [Quit, HideRelay, HideOthers]);
/// The Mac has its menu at the top of the screen, and Cmd+Q belongs to it.
fn menu(cx: &mut App) {
    if !cfg!(target_os = "macos") { return; }
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &HideRelay, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit, None), KeyBinding::new("cmd-h", HideRelay, None), KeyBinding::new("alt-cmd-h", HideOthers, None)]);
    cx.set_menus(vec![Menu::new("Relay").items([MenuItem::action("Hide Relay", HideRelay), MenuItem::action("Hide Others", HideOthers), MenuItem::separator(), MenuItem::action("Quit Relay", Quit)])]);
}

/// The number and the output file of a command Claude leaves running, from what its tool answers.
pub fn shell_started(v: &str) -> Option<(&str, &str)> {
    static SAID: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new(r"^(?:Command|Monitor) [^\n]{0,160}?(?:background \(ID: |with ID: |\(task )([A-Za-z0-9_-]+)").unwrap());
    let c = SAID.captures(v)?;
    let file = v.split_once("Output is being written to: ").map(|x| x.1.lines().next().unwrap_or("")).map(|l| l.find(".output").map_or("", |i| &l[..i + 7])).unwrap_or("");
    Some((c.get(1)?.as_str(), file))
}

/// Calls into the backend. `call` may read files: never run it on the interface's thread.
pub mod backend {
    use crate::util::Args;
    use gpui::{App, Task};
    use serde_json::Value;

    pub fn call(ch: &str, args: Vec<Value>) -> Result<Value, String> {
        let a = Args(args);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::dispatch(ch, &a))).unwrap_or_else(|_| Err(format!("{ch}: internal error")));
        if let Err(e) = &r { log::warn!("[api] {ch}: {e}"); }
        r
    }
    /// Keystrokes and sizes: only hands data to the terminal, in order.
    pub fn send(ch: &str, args: Vec<Value>) { let _ = call(ch, args); }
    /// The same call on a background thread; a failed one answers null.
    pub fn ask(cx: &App, ch: &'static str, args: Vec<Value>) -> Task<Value> {
        // its own thread, not the shared pool: some calls wait for minutes (usage, dialogs)
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || { let _ = tx.send_blocking(call(ch, args).unwrap_or(Value::Null)); });
        cx.background_executor().spawn(async move { rx.recv().await.unwrap_or(Value::Null) })
    }
}

pub fn run() {
    let events = crate::util::connect();
    crate::m_db::init();
    crate::takeover::start();
    gpui_platform::application().with_assets(assets::Assets).run(move |cx: &mut App| {
        gpui_component::init(cx);
        if let Err(e) = cx.text_system().add_fonts(assets::fonts()) { log::warn!("[ui] fonts: {e}"); }
        theme::apply(cx);
        menu(cx);
        let test = std::env::var_os("RELAY_TEST").is_some();
        // tests stay out of the way: on the second screen when there is one, without taking the keyboard
        let main = cx.primary_display().map(|d| d.id());
        let display = if test { cx.displays().into_iter().map(|d| d.id()).find(|d| Some(*d) != main) } else { None };
        let bounds = Bounds::centered(display, size(px(1400.), px(900.)), cx);
        let opts = WindowOptions {
            window_bounds: Some(if test { WindowBounds::Windowed(bounds) } else { WindowBounds::Maximized(bounds) }),
            window_min_size: Some(size(px(720.), px(480.))),
            display_id: display,
            focus: !test,
            window_background: WindowBackgroundAppearance::Opaque,
            app_id: Some("relay-native".into()),
            // on Linux: our own title bar, not one above it
            window_decorations: Some(WindowDecorations::Client),
            // a test window is in the background, where frames are held back: measure without that
            #[cfg(feature = "testing")]
            inactive_frame_interval: None,
            // the Mac's three buttons, in the middle of our bar
            titlebar: Some(TitlebarOptions { traffic_light_position: Some(point(px(14.), px(14.))), ..gpui_component::TitleBar::title_bar_options() }),
            ..gpui_component::TitleBar::window_options()
        };
        let events = events.clone();
        let opened = cx.open_window(opts, |window, cx| {
            window.set_window_title("Relay");
            let view = cx.new(|cx| app::Relay::new(events, window, cx));
            cx.new(|cx| gpui_component::Root::new(view, window, cx))
        });
        cx.spawn(async move |cx| match opened.await {
            Err(e) => { log::error!("[ui] no window: {e}"); let _ = cx.update(|cx| cx.quit()); }
            #[cfg(feature = "testing")]
            Ok(w) => { let _ = cx.update(|cx| testing::start(w.into(), cx)); }
            #[cfg(not(feature = "testing"))]
            Ok(_) => {}
        }).detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.on_app_quit(|_| async { crate::m_terminal::shutdown(); crate::m_updater::install_on_quit(); }).detach();
        crate::m_terminal::start();
        crate::m_sessions::start();
        crate::warm::start();
        crate::m_projects::set_tree_sessions_provider(crate::m_sessions::build_projects_from_cache);
        if crate::m_updater::RUST_BUILD_UPDATES_ENABLED { crate::m_updater::start(); }
        if !test { cx.activate(true); }
    });
}
