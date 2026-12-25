// Drives the window from a script: only in builds with the `testing` feature.
// One command per line on 127.0.0.1:RELAY_TEST_PORT, answered with one line:
//   shot <file.png> | click <x> <y> [right] | move <x> <y> | wheel <x> <y> <dy> | key <keystroke> | text <words> | size
use gpui::*;
use std::io::{BufRead, BufReader, Write};

pub fn start(win: AnyWindowHandle, cx: &mut App) {
    let Some(port) = std::env::var("RELAY_TEST_PORT").ok().and_then(|p| p.parse::<u16>().ok()) else { return };
    let (tx, rx) = async_channel::unbounded::<(String, std::sync::mpsc::Sender<String>)>();
    std::thread::spawn(move || {
        let Ok(l) = std::net::TcpListener::bind(("127.0.0.1", port)) else { return };
        for mut c in l.incoming().flatten() {
            let Ok(r) = c.try_clone() else { continue };
            for line in BufReader::new(r).lines().map_while(Result::ok) {
                let (a, b) = std::sync::mpsc::channel();
                if tx.send_blocking((line, a)).is_err() { return; }
                let _ = writeln!(c, "{}", b.recv().unwrap_or_else(|_| "gone".into()));
            }
        }
    });
    cx.spawn(async move |cx| while let Ok((line, reply)) = rx.recv().await {
        let out = win.update(cx, |_, window, cx| run(&line, window, cx)).unwrap_or_else(|e| e.to_string());
        let _ = reply.send(out);
    }).detach();
}

fn key(s: &str) -> Result<Keystroke, String> { Keystroke::parse(Box::leak(s.to_string().into_boxed_str())).map_err(|e| e.to_string()) }
fn run(line: &str, window: &mut Window, cx: &mut App) -> String {
    let (cmd, rest) = line.split_once(' ').unwrap_or((line, ""));
    let n: Vec<f32> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
    let at = point(px(*n.first().unwrap_or(&0.)), px(*n.get(1).unwrap_or(&0.)));
    let modifiers = Modifiers::default();
    match cmd {
        "shot" => match window.render_to_image().and_then(|i| Ok(i.save(rest)?)) { Ok(()) => "ok".into(), Err(e) => e.to_string() },
        // what Ctrl+V finds: the text of a file
        "clip" => { super::pasted::CLIP.set(std::fs::read_to_string(rest).ok()); "ok".into() }
        // how long the window takes to draw: cost <times>
        "cost" => {
            let mut ms: Vec<f32> = (0..n.first().map_or(20, |n| *n as usize).max(1)).map(|_| { let t = std::time::Instant::now(); window.refresh(); window.draw(cx).clear(cx); t.elapsed().as_secs_f32() * 1000. }).collect();
            ms.sort_by(f32::total_cmp);
            format!("middle {:.1} ms, worst {:.1} ms", ms[ms.len() / 2], ms[ms.len() - 1])
        }
        "size" => format!("{:?} scale {}", window.viewport_size(), window.scale_factor()),
        "move" => { window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }), cx); "ok".into() }
        "click" => {
            let button = if rest.ends_with("right") { MouseButton::Right } else if rest.ends_with("back") { MouseButton::Navigate(NavigationDirection::Back) } else if rest.ends_with("forward") { MouseButton::Navigate(NavigationDirection::Forward) } else { MouseButton::Left };
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: at, pressed_button: None, modifiers }), cx);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: at, modifiers, click_count: 1, first_mouse: false }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: at, modifiers, click_count: 1 }), cx);
            "ok".into()
        }
        // drag x1 y1 x2 y2, let go with "drop"
        "drag" => {
            let to = point(px(n[2]), px(n[3]));


            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1, first_mouse: false }), cx);
            for p in [at + point(px(6.), px(6.)), to, to] { window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position: p, pressed_button: Some(MouseButton::Left), modifiers }), cx); }
            "ok".into()
        }
        "drop" => { window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: at, modifiers, click_count: 1 }), cx); "ok".into() }
        // a file or folder from outside: files x y path
        "files" => {
            let paths = ExternalPaths(vec![std::path::PathBuf::from(rest.splitn(3, ' ').nth(2).unwrap_or(""))].into());
            for e in [FileDropEvent::Entered { position: at, paths }, FileDropEvent::Pending { position: at }, FileDropEvent::Submit { position: at }] { window.dispatch_event(PlatformInput::FileDrop(e), cx); }
            "ok".into()
        }
        "wheel" => { window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Pixels(point(px(0.), px(*n.get(2).unwrap_or(&0.)))), ..Default::default() }), cx); "ok".into() }
        "key" => match key(rest) { Ok(k) => { window.dispatch_keystroke(k, cx); "ok".into() } Err(e) => e },
        "text" => { for c in rest.chars() { if let Ok(k) = key(&if c == ' ' { "space".to_string() } else { c.to_string() }) { window.dispatch_keystroke(k, cx); } } "ok".into() }
        // an event as the backend would send it: emit <channel> <json list>
        "emit" => match rest.split_once(' ').and_then(|(c, j)| Some((c, serde_json::from_str::<serde_json::Value>(j).ok()?))) { Some((c, v)) => { crate::util::emit(c, v); "ok".into() } None => "bad event".into() },
        "restart" => { crate::util::emit("test-restart", serde_json::json!([])); "ok".into() }
        "quit" => { crate::util::quit(); "ok".into() }
        _ => "unknown".into(),
    }
}
