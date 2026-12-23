// The interface. app.rs is the window (sidebar, header, sessions), chat.rs one session's
// conversation, terminal.rs its terminal, theme.rs the look.
mod app;
mod assets;
mod bricks;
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
mod panel; mod pasted;
mod player;
mod projects;
mod terminal;
#[cfg(feature = "testing")]
mod testing;
mod theme;

use gpui::*;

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
            // a test window is in the background, where frames are held back: measure without that
            #[cfg(feature = "testing")]
            inactive_frame_interval: None,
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
