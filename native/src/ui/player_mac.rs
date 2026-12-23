// Sound and pictures of a file on a Mac, through its own AVFoundation. The same calls as the Windows one in player.rs.
#![allow(deprecated)] // the calls that also work on macOS 11
use super::{Info, Picture};
use dispatch2::{MainThreadBound, run_on_main};
use objc2::{AnyThread, rc::Retained, runtime::AnyObject};
use objc2_av_foundation::*;
use objc2_core_foundation::{CGPoint, CGRect, CGSize, CFString};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo};
use objc2_core_media::CMTime;
use objc2_core_video::*;
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use parking_lot::Mutex;
use std::sync::{Arc, atomic::{AtomicBool, Ordering::SeqCst}};

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" { fn CACurrentMediaTime() -> f64; }

fn asset(p: &str) -> Retained<AVURLAsset> { unsafe { AVURLAsset::URLAssetWithURL_options(&NSURL::fileURLWithPath(&NSString::from_str(p)), None) } }
fn secs(t: CMTime) -> f64 { let s = unsafe { t.seconds() }; if s.is_finite() { s.max(0.) } else { 0. } }
/// Width and height as it is seen, and whether it is stored turned.
fn size(a: &AVAsset) -> Option<(f64, f64, bool)> {
    unsafe {
        let t = a.tracksWithMediaType(AVMediaTypeVideo?).firstObject()?;
        let (s, m) = (t.naturalSize(), t.preferredTransform());
        let (w, h) = ((s.width * m.a + s.height * m.c).abs(), (s.width * m.b + s.height * m.d).abs());
        Some((w, h, m.b != 0. || m.c != 0. || m.a < 0. || m.d < 0.)).filter(|_| w >= 1. && h >= 1.)
    }
}

pub fn info(p: &str, video: bool) -> Info {
    objc2::rc::autoreleasepool(|_| {
        let a = asset(p);
        let mut i = Info { long: secs(unsafe { a.duration() }), ..Default::default() };
        if !video { return i; }
        if let Some((w, h, _)) = size(&a) { (i.w, i.h) = (w as f32, h as f32); }
        i.poster = poster(&a).map(|b| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, b)));
        i
    })
}
/// The first picture that shows something, as a PNG.
fn poster(a: &AVAsset) -> Option<Vec<u8>> {
    unsafe {
        let g = AVAssetImageGenerator::assetImageGeneratorWithAsset(a);
        g.setAppliesPreferredTrackTransform(true);
        g.setMaximumSize(CGSize { width: 720., height: 720. });
        // films often start black
        let at = (secs(a.duration()) * 0.1).min(2.);
        let img = g.copyCGImageAtTime_actualTime_error(CMTime::with_seconds(at, 600), std::ptr::null_mut()).map_err(|e| log::info!("[player] no preview: {e}")).ok()?;
        let (w, h) = (CGImage::width(Some(&img)), CGImage::height(Some(&img)));
        let mut rgba = vec![0u8; w * h * 4];
        let space = CGColorSpace::new_device_rgb()?;
        let ctx = CGBitmapContextCreate(rgba.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), CGImageAlphaInfo::PremultipliedLast.0)?;
        CGContext::draw_image(Some(&ctx), CGRect { origin: CGPoint { x: 0., y: 0. }, size: CGSize { width: w as f64, height: h as f64 } }, Some(&img));
        drop(ctx);
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.set_compression(png::Compression::Fast);
        e.write_header().ok()?.write_image_data(&rgba).ok()?;
        Some(out)
    }
}

/// Hands out the pictures. Apple allows that from any one thread at a time.
struct Out(Retained<AVPlayerItemVideoOutput>);
unsafe impl Send for Out {}
impl Out {
    fn take(&self) -> Option<Picture> {
        unsafe {
            let t = self.0.itemTimeForHostTime(CACurrentMediaTime());
            if !self.0.hasNewPixelBufferForItemTime(t) { return None; }
            let b = self.0.copyPixelBufferForItemTime_itemTimeForDisplay(t, std::ptr::null_mut())?;
            if CVPixelBufferLockBaseAddress(&b, CVPixelBufferLockFlags::ReadOnly) != 0 { return None; }
            let (w, h, row, from) = (CVPixelBufferGetWidth(&b), CVPixelBufferGetHeight(&b), CVPixelBufferGetBytesPerRow(&b), CVPixelBufferGetBaseAddress(&b) as *const u8);
            let mut bgra = vec![0u8; w * h * 4];
            if !from.is_null() { for y in 0..h { std::ptr::copy_nonoverlapping(from.add(y * row), bgra.as_mut_ptr().add(y * w * 4), w * 4); } }
            CVPixelBufferUnlockBaseAddress(&b, CVPixelBufferLockFlags::ReadOnly);
            for a in bgra.iter_mut().skip(3).step_by(4) { *a = 255; }
            (!from.is_null() && w > 0 && h > 0).then_some(Picture { w: w as u32, h: h as u32, bgra })
        }
    }
}

/// What the player is asked for: which kind of pixels, and how many.
fn wish(w: f64, h: f64) -> Retained<NSDictionary<NSString, AnyObject>> {
    let k = |s: &'static CFString| unsafe { &*(s as *const CFString as *const NSString) };
    let n = |v: u32| Retained::into_super(Retained::into_super(Retained::into_super(NSNumber::new_u32(v))));
    // more than this is not seen in the window, and has to be copied for every picture
    let s = (1280. / w.max(h)).min(1.);
    unsafe { NSDictionary::from_retained_objects(&[k(kCVPixelBufferPixelFormatTypeKey), k(kCVPixelBufferWidthKey), k(kCVPixelBufferHeightKey)], &[n(kCVPixelFormatType_32BGRA), n((w * s).max(2.) as u32), n((h * s).max(2.) as u32)]) }
}

pub struct Engine { mp: MainThreadBound<Retained<AVPlayer>>, picture: Arc<Mutex<Option<Picture>>>, over: Arc<AtomicBool>, playing: AtomicBool }
impl Engine {
    /// Not on the interface's thread: it waits for that one.
    pub fn open(p: &str, video: bool, muted: bool, tx: async_channel::Sender<()>) -> Result<Self, String> {
        struct Asset(Retained<AVURLAsset>);
        unsafe impl Send for Asset {}
        let a = asset(p);
        if !unsafe { a.isPlayable() } { return Err("this kind of file is not played here".into()); }
        let shown = if video { Some(size(&a).ok_or("it has no picture")?) } else { None };
        let out = shown.map(|(w, h, _)| Out(unsafe { AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&wish(w, h))) }));
        let a = Asset(a);
        let mp = {
            let (a, out) = (&a, &out);
            struct Both<'a>(&'a Asset, &'a Option<Out>);
            unsafe impl Send for Both<'_> {}
            let both = Both(a, out);
            run_on_main(move |mtm| unsafe {
                let both = both;
                let item = AVPlayerItem::playerItemWithAsset(&both.0.0, mtm);
                // filmed upright: stored on its side
                if shown.is_some_and(|s| s.2) { item.setVideoComposition(Some(&AVVideoComposition::videoCompositionWithPropertiesOfAsset(&both.0.0))); }
                if let Some(o) = both.1 { item.addOutput(&o.0); }
                let mp = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
                mp.setMuted(muted);
                MainThreadBound::new(mp, mtm)
            })
        };
        let (picture, over) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        if let Some(o) = out {
            let (picture, over) = (picture.clone(), over.clone());
            std::thread::spawn(move || {
                let o = o;
                while !over.load(SeqCst) {
                    objc2::rc::autoreleasepool(|_| if let Some(p) = o.take() { *picture.lock() = Some(p); let _ = tx.try_send(()); });
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
            });
        }
        Ok(Self { mp, picture, over, playing: AtomicBool::new(false) })
    }
    fn with<R: Send>(&self, f: impl Send + FnOnce(&AVPlayer) -> R) -> R { self.mp.get_on_main(|p| f(p)) }
    pub fn play(&self) { self.playing.store(true, SeqCst); self.with(|p| unsafe { p.play() }); }
    pub fn pause(&self) { self.playing.store(false, SeqCst); self.with(|p| unsafe { p.pause() }); }
    pub fn volume(&self, v: f64) { self.with(|p| unsafe { p.setVolume(v as f32) }); }
    pub fn mute(&self, on: bool) { self.with(|p| unsafe { p.setMuted(on) }); }
    pub fn seek(&self, to: f64) {
        self.with(|p| unsafe { let near = CMTime::with_seconds(0.05, 600); p.seekToTime_toleranceBefore_toleranceAfter(CMTime::with_seconds(to, 600), near, near) });
    }
    pub fn failed(&self) -> bool { self.with(|p| unsafe { p.currentItem().is_some_and(|i| i.status() == AVPlayerItemStatus::Failed) }) }
    pub fn picture(&self) -> Option<Picture> { self.picture.lock().take() }
    /// where it is, how long it is, and whether it is over
    pub fn time(&self) -> (f64, f64, bool) {
        let (at, long, still) = self.with(|p| unsafe { (secs(p.currentTime()), p.currentItem().map_or(0., |i| secs(i.duration())), p.rate() == 0.) });
        (at, long, still && self.playing.load(SeqCst) && long > 0. && at >= long - 0.1)
    }
}
impl Drop for Engine { fn drop(&mut self) { self.over.store(true, SeqCst); self.pause(); } }

#[cfg(test)]
mod tests {
    use core::prelude::v1::test; // gpui has a macro of the same name
    #[test]
    fn details_of_a_sound() {
        // every Mac has these
        let i = super::info("/System/Library/Sounds/Glass.aiff", false);
        assert!(i.long > 0.3 && i.long < 5., "{}", i.long);
        assert!(super::info("/not/here.mp4", true).poster.is_none());
    }
}
