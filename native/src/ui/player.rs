//! Videos and sounds that play inside Relay. Windows' own media engine does the reading, the sound and the timing;
//! the pictures of a video are handed to the window one by one.
use super::{backend::ask, theme};
use gpui::prelude::*;
use gpui::*;
use std::{cell::{Cell, RefCell}, path::Path, rc::Rc, sync::{Arc, atomic::{AtomicU32, Ordering::Relaxed}}, time::Duration};

fn ext(p: &str) -> String { Path::new(p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }
pub fn is_sound(p: &str) -> bool { matches!(ext(p).as_str(), "mp3" | "wav" | "flac" | "ogg" | "oga" | "opus" | "m4a" | "aac" | "wma") }
pub fn is_video(p: &str) -> bool { matches!(ext(p).as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv") }
/// Whether Relay plays it itself. Elsewhere its own app does.
pub fn plays(p: &str) -> bool { !cfg!(target_os = "linux") && (is_sound(p) || is_video(p)) }
/// "0:07", "1:02:03"
fn clock(s: f64) -> String {
    let s = s.max(0.) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
/// "PDF | 1.2 MB"
pub fn about(p: &str) -> String {
    let kind = Path::new(p).extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
    let size = std::fs::metadata(p).map(|m| m.len() as f64).ok().map(|n| if n >= 1e9 { format!("{:.1} GB", n / 1e9) } else if n >= 1e6 { format!("{:.1} MB", n / 1e6) } else { format!("{} KB", (n / 1e3).ceil()) });
    [Some(kind).filter(|k| !k.is_empty()), size].into_iter().flatten().collect::<Vec<_>>().join(" | ")
}
/// How large something of `w` x `h` is shown in a space of `mw` x `mh`.
fn fit(w: f32, h: f32, mw: f32, mh: f32, grow: bool) -> (f32, f32) {
    let k = (mw / w.max(1.)).min(mh / h.max(1.));
    let k = if grow { k } else { k.min(1.) };
    ((w * k).max(1.), (h * k).max(1.))
}

/// What is known of a file before it plays.
#[derive(Default)]
struct Info { w: f32, h: f32, long: f64, poster: Option<Arc<Image>> }
pub struct Picture { w: u32, h: u32, bgra: Vec<u8> }

#[derive(Clone, PartialEq)]
enum At { Rest, Opening, Playing, Paused, Failed }

/// How loud everything plays, 0 to 1. One for all, and kept.
static VOLUME: once_cell::sync::Lazy<AtomicU32> = once_cell::sync::Lazy::new(|| AtomicU32::new((crate::m_db::get_setting("nativeVolume").as_f64().unwrap_or(1.) as f32).clamp(0., 1.).to_bits()));
fn volume() -> f32 { f32::from_bits(VOLUME.load(Relaxed)) }
/// The ear hears steps, not amounts: half way along sounds about half as loud.
fn loudness(v: f32) -> f64 { (v * v) as f64 }
const VOICE: f32 = 64.;

/// It should be shown large.
pub struct Grow;
pub struct Player {
    pub path: String,
    video: bool,
    info: Info,
    engine: Option<Arc<engine::Engine>>,
    frame: Option<Arc<RenderImage>>,
    at: At,
    pos: f64,
    muted: bool,
    /// The volume bar is out: the pointer is on the speaker, or holds the bar. `turns` counts the times it went in or out.
    voice: bool,
    held: bool,
    turns: usize,
    voice_bar: Rc<Cell<Bounds<Pixels>>>,
    /// Shown over everything, as large as fits.
    pub big: bool,
    bar: Rc<Cell<Bounds<Pixels>>>,
}
impl EventEmitter<Grow> for Player {}
thread_local!(static NOW: RefCell<Option<WeakEntity<Player>>> = const { RefCell::new(None) });

/// Whatever plays now is paused.
pub fn hush(cx: &mut App) {
    if let Some(p) = NOW.with_borrow(|n| n.clone()).and_then(|p| p.upgrade()) { p.update(cx, |p, cx| p.pause(cx)); }
}

impl Player {
    pub fn new(path: String, cx: &mut Context<Self>) -> Self {
        let (p, video) = (path.clone(), is_video(&path));
        let job = cx.background_spawn(async move { engine::info(&p, video) });
        cx.spawn(async move |this, cx| {
            let i = job.await;
            let _ = this.update(cx, |t, cx| { t.info = i; cx.notify(); });
        }).detach();
        cx.on_release(|t, cx| {
            if let Some(f) = t.frame.take() { cx.drop_image(f, None); }
            // closing can take a moment
            if let Some(e) = t.engine.take() { cx.background_spawn(async move { drop(e) }).detach(); }
        }).detach();
        Self { path, video, info: Info::default(), engine: None, frame: None, at: At::Rest, pos: 0., muted: false, voice: false, held: false, turns: 0, voice_bar: Default::default(), big: false, bar: Default::default() }
    }
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        match self.at {
            At::Playing => self.pause(cx),
            At::Opening => {}
            At::Paused => { self.alone(cx); if let Some(e) = &self.engine { if self.info.long > 0. && self.pos >= self.info.long - 0.05 { self.pos = 0.; e.seek(0.); } e.volume(loudness(volume())); e.play(); } self.at = At::Playing; self.run(cx); }
            At::Rest | At::Failed => self.start(cx),
        }
        cx.notify();
    }
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        if self.at != At::Playing { return; }
        if let Some(e) = &self.engine { e.pause(); }
        self.at = At::Paused;
        cx.notify();
    }
    /// One at a time: whatever was playing stops.
    fn alone(&self, cx: &mut Context<Self>) {
        let me = cx.weak_entity();
        let old = NOW.with_borrow_mut(|n| n.replace(me.clone()));
        if let Some(o) = old.filter(|o| *o != me).and_then(|o| o.upgrade()) { cx.defer(move |cx| o.update(cx, |p, cx| p.pause(cx))); }
    }
    fn start(&mut self, cx: &mut Context<Self>) {
        self.alone(cx);
        self.at = At::Opening;
        let (tx, rx) = async_channel::bounded(1);
        let (p, video, muted) = (self.path.clone(), self.video, self.muted);
        let job = cx.background_spawn(async move { engine::Engine::open(&p, video, muted, tx) });
        cx.spawn(async move |this, cx| {
            match job.await {
                Ok(e) => { let _ = this.update(cx, |t, cx| { t.engine = Some(Arc::new(e)); if t.at == At::Opening { t.at = At::Playing; if let Some(e) = &t.engine { e.volume(loudness(volume())); e.play(); } } t.run(cx); cx.notify(); }); }
                Err(e) => { log::warn!("[player] {e}"); let _ = this.update(cx, |t, cx| { t.at = At::Failed; cx.notify(); }); return; }
            }
            // a picture is ready (or it failed)
            while rx.recv().await.is_ok() {
                if this.update(cx, |t, cx| t.fresh(cx)).is_err() { break; }
            }
        }).detach();
    }
    fn fresh(&mut self, cx: &mut Context<Self>) {
        let Some(e) = &self.engine else { return };
        if e.failed() { self.at = At::Failed; self.engine = None; cx.notify(); return; }
        if let Some(p) = e.picture() {
            let Some(b) = image::RgbaImage::from_raw(p.w, p.h, p.bgra) else { return };
            if self.info.w < 1. { (self.info.w, self.info.h) = (p.w as f32, p.h as f32); }
            // the old one leaves the graphics card right away
            if let Some(old) = self.frame.replace(Arc::new(RenderImage::new(vec![image::Frame::new(b)]))) { cx.drop_image(old, None); }
            cx.notify();
        }
    }
    /// Moves the time along while it plays.
    fn run(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let go = this.update(cx, |t, cx| {
                if t.at != At::Playing { return false; }
                let Some(e) = &t.engine else { return false };
                if e.failed() { t.at = At::Failed; t.engine = None; cx.notify(); return false; }
                let (pos, long, ended) = e.time();
                t.pos = pos;
                if long > 0. { t.info.long = long; }
                if ended { t.at = At::Paused; t.pos = t.info.long; }
                cx.notify();
                !ended
            });
            if !go.unwrap_or(false) { break; }
        }).detach();
    }
    /// The picture's size in the chat.
    fn small(&self) -> (f32, f32) {
        let (w, h) = if self.info.w >= 1. { fit(self.info.w, self.info.h, 720., 420., false) } else { (640., 360.) };
        (w.max(220.), h)
    }
    /// What stands in its place while it is shown large.
    pub fn gap(&self) -> Div {
        let (w, h) = self.small();
        div().w(px(w)).max_w_full().h(px(h + 74.)).rounded(px(6.)).bg(theme::plate()).flex().items_center().justify_center().text_color(theme::t4()).child("Shown large")
    }
    fn seek(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.bar.get();
        if self.info.long <= 0. || b.size.width <= px(0.) { return; }
        self.pos = (((x - b.left()) / b.size.width).clamp(0., 1.) as f64) * self.info.long;
        match &self.engine { Some(e) => e.seek(self.pos), None => return self.start(cx) }
        cx.notify();
    }
    fn set_volume(&mut self, v: f32, cx: &mut Context<Self>) {
        let v = v.clamp(0., 1.);
        VOLUME.store(v.to_bits(), Relaxed);
        if self.muted && v > 0. { self.muted = false; }
        if let Some(e) = &self.engine { e.volume(loudness(v)); e.mute(self.muted); }
        cx.notify();
    }
    fn save_volume(cx: &App) { ask(cx, "set-setting", vec![serde_json::json!("nativeVolume"), serde_json::json!(volume())]).detach(); }
    fn voice_at(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let b = self.voice_bar.get();
        if b.size.width > px(0.) { self.set_volume((x - b.left()) / b.size.width, cx); }
    }
    fn let_go(&mut self, p: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.held { return; }
        self.held = false;
        let b = self.voice_bar.get();
        // the speaker is right beside the bar
        if !(p.x > b.left() - px(8.) && p.x < b.right() + px(36.) && p.y > b.top() && p.y < b.bottom()) { self.show_voice(false, cx); }
        Self::save_volume(cx);
        cx.notify();
    }
    fn show_voice(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.voice == on { return; }
        (self.voice, self.turns) = (on, self.turns + 1);
        cx.notify();
    }
    /// The speaker, with the volume bar that comes out of it.
    fn speaker(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let v = if self.muted { 0. } else { volume() };
        let (at, held, me) = (self.voice_bar.clone(), self.held, cx.entity());
        let bar = div().id("volume").relative().ml(px(6.)).w(px(VOICE)).h(px(28.)).flex().items_center().cursor_pointer()
            .child(canvas(move |b, _, _| at.set(b), move |_, _, window, _| {
                if !held { return; }
                // held: it follows the pointer also beside the bar
                let m = me.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| if phase == DispatchPhase::Capture { m.update(cx, |t, cx| if e.pressed_button == Some(MouseButton::Left) { t.voice_at(e.position.x, cx) } else { t.let_go(e.position, cx) }); cx.stop_propagation(); });
                window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture {
                    me.update(cx, |t, cx| t.let_go(e.position, cx));
                });
            }).absolute().inset_0())
            .child(div().relative().w_full().h(px(4.)).rounded(px(2.)).bg(theme::plate3()).child(div().h_full().rounded(px(2.)).w(relative(v)).bg(theme::paper()))
                .child(div().absolute().top(px(-3.)).left(px((VOICE - 10.) * v)).size(px(10.)).rounded(px(5.)).bg(theme::paper())))
            .on_mouse_down(MouseButton::Left, cx.listener(|t, e: &MouseDownEvent, _, cx| { cx.stop_propagation(); t.held = true; t.voice_at(e.position.x, cx); }))
            // a click so quick that nothing was drawn in between
            .on_mouse_up(MouseButton::Left, cx.listener(|t, e: &MouseUpEvent, _, cx| t.let_go(e.position, cx)));
        let slot = div().flex_none().h(px(28.)).overflow_hidden();
        let (open, full) = (self.voice, VOICE + 12.);
        let slot = if self.turns == 0 { slot.w(px(0.)).into_any_element() } else {
            slot.child(bar).with_animation(("voice", self.turns), Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()), move |d, t| { let k = if open { t } else { 1. - t }; d.w(px(full * k)).opacity(k) }).into_any_element()
        };
        div().id("speaker").flex_none().flex().items_center().child(slot)
            .child(Self::button("mute", if v <= 0. { "mute" } else { "sound" }).on_click(cx.listener(|t, _, _, cx| {
                cx.stop_propagation();
                // turned all the way down: the click brings the sound back
                if !t.muted && volume() <= 0. { t.set_volume(0.5, cx); return Self::save_volume(cx); }
                t.muted = !t.muted;
                if let Some(e) = &t.engine { e.mute(t.muted); }
                cx.notify();
            })))
            .on_hover(cx.listener(|t, on: &bool, _, cx| if *on || !t.held { t.show_voice(*on, cx); }))
            .on_scroll_wheel(cx.listener(|t, e: &ScrollWheelEvent, _, cx| {
                let y = f32::from(e.delta.pixel_delta(px(20.)).y);
                if y == 0. { return; }
                cx.stop_propagation();
                t.set_volume(((if t.muted { 0. } else { volume() }) * 20.).round() / 20. + 0.05 * y.signum(), cx);
                Self::save_volume(cx);
            }))
    }
    fn button(id: &'static str, icon: &'static str) -> Stateful<Div> {
        div().id(id).flex_none().size(px(28.)).flex().items_center().justify_center().rounded(px(4.)).cursor_pointer().hover(|s| s.bg(theme::plate3())).child(svg().path(format!("ui/{icon}.svg")).size(px(16.)).text_color(theme::t2()))
    }
    fn controls(&self, name: Option<String>, cx: &mut Context<Self>) -> Div {
        let part = if self.info.long > 0. { (self.pos / self.info.long).clamp(0., 1.) as f32 } else { 0. };
        let bar = self.bar.clone();
        let narrow = self.bar.get().size.width < px(280.);
        let playing = matches!(self.at, At::Playing | At::Opening);
        let time = if self.at == At::Failed { "Can't be played here".to_string() } else if self.info.long > 0. { format!("{} / {}", clock(self.pos), clock(self.info.long)) } else { clock(self.pos) };
        let track = div().id("bar").relative().w_full().h(px(14.)).flex().items_center().cursor_pointer()
            .child(canvas(move |b, _, _| bar.set(b), |_, _, _, _| {}).absolute().inset_0())
            .child(div().w_full().h(px(4.)).rounded(px(2.)).bg(theme::plate3()).child(div().h_full().rounded(px(2.)).w(relative(part)).bg(theme::accent())))
            .on_mouse_down(MouseButton::Left, cx.listener(|t, e: &MouseDownEvent, _, cx| { cx.stop_propagation(); t.seek(e.position.x, cx); }))
            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, _, cx| if e.pressed_button == Some(MouseButton::Left) { t.seek(e.position.x, cx); }));
        div().w_full().px(px(8.)).pb(px(6.)).pt(px(2.)).child(track).child(div().flex().items_center().gap(px(4.))
            .child(Self::button("play", if playing { "pause" } else { "play" }).on_click(cx.listener(|t, _, _, cx| { cx.stop_propagation(); t.toggle(cx); })))
            .children(name.map(|n| div().min_w_0().truncate().pl(px(4.)).text_size(px(15.)).text_color(theme::t1()).child(n)))
            .child(div().flex_1())
            .children((!(self.voice && narrow)).then(|| div().flex_none().px(px(4.)).text_size(px(13.)).text_color(theme::t3()).child(time)))
            .child(self.speaker(cx))
            .child(if self.at == At::Failed || self.big || !self.video { Self::button("out", "open").on_click(cx.listener(|t, _, _, cx| { cx.stop_propagation(); t.pause(cx); ask(cx, "rl-open-file", vec![serde_json::json!(t.path)]).detach(); })) }
                else { Self::button("grow", "grow").on_click(cx.listener(|_, _, _, cx| { cx.stop_propagation(); cx.emit(Grow); })) }))
    }
}
impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path).to_string();
        if !self.video { return div().id("sound").w(px(440.)).max_w_full().pt(px(6.)).rounded(px(6.)).bg(theme::plate()).child(self.controls(Some(name), cx)); }
        let v = window.viewport_size();
        let (iw, ih) = if self.info.w >= 1. { (self.info.w, self.info.h) } else { (640., 360.) };
        let (w, h) = if self.big { fit(iw, ih, f32::from(v.width) - 120., f32::from(v.height) - 170., true) } else { self.small() };
        let mut screen = div().id("screen").relative().w_full().bg(black()).flex().items_center().justify_center().overflow_hidden().cursor_pointer();
        screen.style().aspect_ratio = Some(w.max(220.) / h);
        let screen = match (&self.frame, &self.info.poster) {
            (Some(f), _) => screen.child(img(f.clone()).size_full().object_fit(ObjectFit::Contain)),
            (None, Some(p)) => screen.child(img(p.clone()).size_full().object_fit(ObjectFit::Contain)),
            _ => screen,
        };
        let idle = !matches!(self.at, At::Playing | At::Opening);
        div().id("video").w(px(w.max(220.))).max_w_full().rounded(px(6.)).overflow_hidden().bg(theme::plate())
            .child(screen.children(idle.then(|| div().absolute().inset_0().flex().items_center().justify_center().child(div().size(px(52.)).flex().items_center().justify_center().rounded(px(26.)).bg(hsla(0., 0., 0., 0.6)).child(svg().path("ui/play.svg").size(px(24.)).text_color(white())))))
                .on_click(cx.listener(|t, _, _, cx| { cx.stop_propagation(); t.toggle(cx); })))
            .child(div().px(px(12.)).pt(px(8.)).truncate().text_size(px(14.)).line_height(px(18.)).text_color(theme::t2()).child(name))
            .child(self.controls(None, cx))
    }
}

#[cfg(windows)]
mod engine {
    use super::{Info, Picture};
    use parking_lot::Mutex;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering::SeqCst}};
    use windows::{
        core::{HSTRING, Interface},
        Foundation::{TimeSpan, TypedEventHandler},
        Graphics::DirectX::Direct3D11::IDirect3DSurface,
        Media::{Core::MediaSource, Playback::MediaPlayer},
        Storage::{StorageFile, FileProperties::{ThumbnailMode, ThumbnailType, ThumbnailOptions}, Streams::DataReader},
        Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*, Dxgi::{Common::*, IDXGISurface}},
        Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface,
    };

    fn file(p: &str) -> windows::core::Result<StorageFile> { StorageFile::GetFileFromPathAsync(&HSTRING::from(p.replace('/', "\\")))?.join() }
    pub fn info(p: &str, video: bool) -> Info {
        let mut i = Info::default();
        let r = (|| -> windows::core::Result<()> {
            let f = file(p)?;
            let secs = |t: TimeSpan| t.Duration as f64 / 1e7;
            if !video { i.long = secs(f.Properties()?.GetMusicPropertiesAsync()?.join()?.Duration()?); return Ok(()); }
            let v = f.Properties()?.GetVideoPropertiesAsync()?.join()?;
            (i.w, i.h, i.long) = (v.Width()? as f32, v.Height()? as f32, secs(v.Duration()?));
            // filmed upright: stored on its side
            if matches!(v.Orientation()?.0, 90 | 270) { std::mem::swap(&mut i.w, &mut i.h); }
            let t = f.GetThumbnailAsync(ThumbnailMode::SingleItem, 720, ThumbnailOptions::UseCurrentScale)?.join()?;
            // no preview: Windows gives the icon of the app that opens it
            if t.Type()? != ThumbnailType::Image { return Ok(()); }
            let n = t.Size()? as u32;
            let r = DataReader::CreateDataReader(&t)?;
            r.LoadAsync(n)?.join()?;
            let mut b = vec![0u8; n as usize];
            r.ReadBytes(&mut b)?;
            let kind = if b.starts_with(b"BM") { gpui::ImageFormat::Bmp } else if b.starts_with(&[0x89, b'P']) { gpui::ImageFormat::Png } else { gpui::ImageFormat::Jpeg };
            i.poster = Some(Arc::new(gpui::Image::from_bytes(kind, b)));
            Ok(())
        })();
        if let Err(e) = r { log::info!("[player] no details: {e}"); }
        i
    }

    struct Card { dev: ID3D11Device, ctx: ID3D11DeviceContext, tex: ID3D11Texture2D, read: ID3D11Texture2D, out: IDirect3DSurface, w: u32, h: u32 }
    // only used by one frame at a time, behind a lock
    unsafe impl Send for Card {}
    impl Card {
        fn new(w: u32, h: u32) -> windows::core::Result<Self> {
            unsafe {
                let (mut dev, mut ctx) = (None, None);
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx))?;
                let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
                let _ = dev.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
                let mut d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, CPUAccessFlags: 0, MiscFlags: 0 };
                let (mut tex, mut read) = (None, None);
                dev.CreateTexture2D(&d, None, Some(&mut tex))?;
                (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
                dev.CreateTexture2D(&d, None, Some(&mut read))?;
                let (tex, read) = (tex.unwrap(), read.unwrap());
                let out = CreateDirect3D11SurfaceFromDXGISurface(&tex.cast::<IDXGISurface>()?)?.cast()?;
                Ok(Self { dev, ctx, tex, read, out, w, h })
            }
        }
        fn take(&self, p: &MediaPlayer) -> windows::core::Result<Picture> {
            p.CopyFrameToVideoSurface(&self.out)?;
            let (w, h) = (self.w as usize, self.h as usize);
            let mut bgra = vec![0u8; w * h * 4];
            unsafe {
                self.dev.GetDeviceRemovedReason()?;
                self.ctx.CopyResource(&self.read, &self.tex);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                self.ctx.Map(&self.read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
                for y in 0..h { std::ptr::copy_nonoverlapping((m.pData as *const u8).add(y * m.RowPitch as usize), bgra.as_mut_ptr().add(y * w * 4), w * 4); }
                self.ctx.Unmap(&self.read, 0);
            }
            for a in bgra.iter_mut().skip(3).step_by(4) { *a = 255; }
            Ok(Picture { w: self.w, h: self.h, bgra })
        }
    }

    #[derive(Default)]
    struct Shared { picture: Mutex<Option<Picture>>, card: Mutex<Option<Card>>, failed: AtomicBool, ended: AtomicBool }
    pub struct Engine { mp: MediaPlayer, s: Arc<Shared> }
    impl Engine {
        pub fn open(p: &str, video: bool, muted: bool, tx: async_channel::Sender<()>) -> Result<Self, String> {
            let s = Arc::new(Shared::default());
            let mp = (|| -> windows::core::Result<MediaPlayer> {
                let mp = MediaPlayer::new()?;
                // not in Windows' own media keys and overlay
                mp.CommandManager()?.SetIsEnabled(false)?;
                mp.SetAutoPlay(false)?;
                mp.SetIsMuted(muted)?;
                let (s1, t1) = (s.clone(), tx.clone());
                mp.MediaFailed(&TypedEventHandler::new(move |_, e: windows::core::Ref<windows::Media::Playback::MediaPlayerFailedEventArgs>| {
                    if let Some(e) = e.as_ref() { log::warn!("[player] {:?} {}", e.Error().map(|x| x.0), e.ErrorMessage().unwrap_or_default()); }
                    s1.failed.store(true, SeqCst);
                    let _ = t1.try_send(());
                    Ok(())
                }))?;
                let s2 = s.clone();
                mp.MediaEnded(&TypedEventHandler::new(move |_, _| { s2.ended.store(true, SeqCst); Ok(()) }))?;
                if video {
                    mp.SetIsVideoFrameServerEnabled(true)?;
                    let s3 = s.clone();
                    mp.VideoFrameAvailable(&TypedEventHandler::new(move |p: windows::core::Ref<MediaPlayer>, _| {
                        let Some(p) = p.as_ref() else { return Ok(()) };
                        let mut card = s3.card.lock();
                        if card.is_none() {
                            let n = p.PlaybackSession()?;
                            let (w, h) = (n.NaturalVideoWidth()?, n.NaturalVideoHeight()?);
                            if w == 0 || h == 0 { return Ok(()); }
                            // more than this is not seen in the window, and has to be copied for every picture
                            let k = (1280. / w.max(h) as f32).min(1.);
                            match Card::new(((w as f32 * k) as u32).max(2), ((h as f32 * k) as u32).max(2)) { Ok(c) => *card = Some(c), Err(e) => { log::warn!("[player] graphics: {e}"); s3.failed.store(true, SeqCst); let _ = tx.try_send(()); return Ok(()); } }
                        }
                        match card.as_ref().unwrap().take(p) { Ok(x) => { *s3.picture.lock() = Some(x); let _ = tx.try_send(()); } Err(e) => { log::debug!("[player] picture: {e}"); *card = None; } }
                        Ok(())
                    }))?;
                }
                mp.SetSource(&MediaSource::CreateFromStorageFile(&file(p)?)?)?;
                Ok(mp)
            })().map_err(|e| e.to_string())?;
            Ok(Self { mp, s })
        }
        pub fn play(&self) { self.s.ended.store(false, SeqCst); let _ = self.mp.Play(); }
        pub fn pause(&self) { let _ = self.mp.Pause(); }
        pub fn volume(&self, v: f64) { let _ = self.mp.SetVolume(v); }
        pub fn mute(&self, on: bool) { let _ = self.mp.SetIsMuted(on); }
        pub fn seek(&self, to: f64) { self.s.ended.store(false, SeqCst); let _ = self.mp.PlaybackSession().and_then(|p| p.SetPosition(TimeSpan { Duration: (to * 1e7) as i64 })); }
        pub fn failed(&self) -> bool { self.s.failed.load(SeqCst) }
        pub fn picture(&self) -> Option<Picture> { self.s.picture.lock().take() }
        /// where it is, how long it is, and whether it is over
        pub fn time(&self) -> (f64, f64, bool) {
            let t = |x: windows::core::Result<TimeSpan>| x.map(|t| t.Duration as f64 / 1e7).unwrap_or(0.);
            let Ok(p) = self.mp.PlaybackSession() else { return (0., 0., false) };
            (t(p.Position()), t(p.NaturalDuration()), self.s.ended.load(SeqCst))
        }
    }
    impl Drop for Engine { fn drop(&mut self) { let _ = self.mp.Close(); } }
}
#[cfg(target_os = "macos")]
#[path = "player_mac.rs"]
mod engine;
/// On Linux they open in another app.
#[cfg(not(any(windows, target_os = "macos")))]
mod engine {
    use super::{Info, Picture};
    pub fn info(_: &str, _: bool) -> Info { Info::default() }
    pub struct Engine;
    impl Engine {
        pub fn open(_: &str, _: bool, _: bool, _: async_channel::Sender<()>) -> Result<Self, String> { Err("not on this system yet".into()) }
        pub fn play(&self) {}
        pub fn pause(&self) {}
        pub fn mute(&self, _: bool) {}
        pub fn volume(&self, _: f64) {}
        pub fn seek(&self, _: f64) {}
        pub fn failed(&self) -> bool { false }
        pub fn picture(&self) -> Option<Picture> { None }
        pub fn time(&self) -> (f64, f64, bool) { (0., 0., false) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn what_plays_and_how_large() {
        assert!(is_video("C:\\a b\\Clip.MP4") && is_sound("x/y.mp3") && plays("a.mp4") != cfg!(target_os = "linux") && !plays("a.pdf") && !plays("mp4"));
        assert_eq!((clock(7.9), clock(3723.), clock(-1.)), ("0:07".into(), "1:02:03".into(), "0:00".into()));
        assert_eq!(fit(1080., 1920., 720., 420., false), (236.25, 420.));
        assert_eq!(fit(100., 50., 720., 420., false), (100., 50.));
        assert_eq!(fit(100., 50., 400., 400., true), (400., 200.));
    }
}
