//! The "+" buttons of the message box: they rise upright out of the cross, tip over and land in one block with the buttons beside it.
use gpui::*;

pub const H: f32 = 34.;
pub const GAP: f32 = 6.;
const N: usize = 7;
/// They leave one after the other, this far apart, up to `LOOSE` later than that, and need `LAND` to come to rest.
const NEXT: f32 = 20.;
const LOOSE: f32 = 16.;
const LEAN: f32 = 45.;
pub const LAND: f32 = 460.;
/// The whole movement, in ms. Closing plays it backwards, faster, and slows down to its end.
pub const ALL: f32 = (N - 1) as f32 * NEXT + LOOSE + LEAN + LAND;
pub const BACK: f32 = 1.45;
/// Where the movement is, `t` (0 to 1) after it turned around at `from`.
pub fn clock(open: bool, from: f32, t: f32) -> f32 { let t = t.clamp(0., 1.); if open { from + (ALL - from) * t } else { from * (1. - t) * (1. - t) } }

/// How one button is thrown: when, how high (part of the block's height), to which side it tips, and how lively.
#[derive(Clone, Copy, Debug)]
pub struct Toss { at: f32, level: f32, side: f32, give: f32 }
/// A new throw for every `seed`.
pub fn toss(seed: u32) -> [Toss; N] {
    let dice = |i: usize, k: u64| { let mut z = (seed as u64) << 16 | (i as u64) << 8 | k; for _ in 0..2 { z = z.wrapping_add(0x9e37_79b9_7f4a_7c15); z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9); z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb); z ^= z >> 31; } (z >> 40) as f32 / (1u64 << 24) as f32 };
    let order = |k: u64| { let mut l: Vec<usize> = (0..N).collect(); l.sort_by(|a, b| dice(*a, k).total_cmp(&dice(*b, k))); l };
    let (when, high) = (order(1), order(2));
    std::array::from_fn(|i| Toss {
        at: when[i] as f32 * NEXT + dice(i, 3) * LOOSE,
        level: 0.35 + 0.65 * high[i] as f32 / (N - 1) as f32,
        side: if dice(i, 4) < 0.4 { -1. } else { 1. },
        give: 0.56 + 0.2 * dice(i, 5),
    })
}
/// From 0 to 1 like a spring: a soft start, and below `damp` 1 a little too far and back. `speed` per ms.
pub fn spring(ms: f32, speed: f32, damp: f32) -> f32 {
    if ms <= 0. { return 0.; }
    if damp >= 1. { return 1. - (-speed * ms).exp() * (1. + speed * ms); }
    let (d, w) = (damp * speed, speed * (1. - damp * damp).sqrt());
    1. - (-d * ms).exp() * ((w * ms).cos() + d / w * (w * ms).sin())
}
/// The same, but at rest for sure once `LAND` is over.
pub fn rest(ms: f32, speed: f32, damp: f32) -> f32 { let t = (ms / LAND).clamp(0., 1.); 1. - (1. - spring(ms, speed, damp)) * (1. - t * t * t * t) }

/// Where a button lies: from the left edge of the cross, and from the bottom of its row up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot { pub x: f32, pub y: f32, pub w: f32 }
/// A button on its way: its middle, its angle in degrees (90 is upright), the size of its word, and whether it lies in its place.
#[derive(Clone, Copy, Debug)]
pub struct Pose { pub x: f32, pub y: f32, pub turn: f32, pub out: bool, pub word: f32, pub down: bool }

/// All in one line beside the cross if there is `room`. Otherwise every row ends at the same edge. The last two go right beside the cross if they fit; the other buttons there (which end at `base`) move over by the third value.
/// `full` is where the row of buttons at the very bottom ends: rows of their own reach for it if it is near.
pub fn block(ws: &[f32; N], base: f32, room: f32, full: f32) -> (Vec<Spot>, f32, f32) {
    let len = |l: &[usize]| l.iter().map(|&i| ws[i] + GAP).sum::<f32>() - GAP;
    let all = len(&[0, 1, 2, 3, 4, 5, 6]) + GAP;
    if base + all <= room {
        let mut x = H + 8.;
        return (ws.iter().map(|&w| { let s = Spot { x, y: 0., w }; x += w + GAP; s }).collect(), 0., all);
    }
    let low = base + GAP + len(&[5, 6]);
    let (rows, side): (Vec<Vec<usize>>, bool) = if low <= room { (vec![vec![0, 1, 2, 3, 4]], true) } else { (vec![vec![0, 1, 2, 3], vec![4, 5, 6]], false) };
    let edge = rows.iter().map(|l| len(l)).fold(if side { low } else { base }, f32::max);
    let edge = if !side && full > edge && full < edge + 80. { full } else { edge };
    let mut o = vec![Spot { x: 0., y: 0., w: 0. }; N];
    for (r, l) in rows.iter().enumerate() {
        let (more, mut x) = ((edge - len(l)) / l.len() as f32, 0.);
        for &i in l { o[i] = Spot { x, y: (rows.len() - r) as f32 * (H + GAP), w: ws[i] + more }; x += o[i].w + GAP; }
    }
    let mut over = 0.;
    if side {
        // where the row above came out longer, these two make up for it
        let (more, mut x) = ((edge - low) / 2., H + 8.);
        for i in [5, 6] { o[i] = Spot { x, y: 0., w: ws[i] + more }; x += o[i].w + GAP; over += o[i].w + GAP; }
    }
    (o, rows.len() as f32 * (H + GAP), over)
}
/// How much taller the box is. In one line it only makes way while they are in the air.
pub fn air(tall: f32, ms: f32) -> f32 {
    let up = spring(ms, 0.036, 1.);
    if tall > 0. { tall * up } else { (H + GAP) * (up - rest(ms - (ALL - LAND), 0.02, 1.)) }
}
pub fn pose(b: Spot, toss: &Toss, tall: f32, ms: f32) -> Pose {
    let tall = if tall > 0. { tall } else { H + GAP };
    let s = ms - toss.at;
    let go = s - LEAN;
    let turn = 90. * toss.side * (1. - rest(go, 0.021, toss.give));
    let k = rest(go, 0.019, 0.8);
    let (sin, cos) = turn.to_radians().sin_cos();
    // standing, its highest corner is at its level, below the text; then it goes to its row
    let m = k.clamp(0., 1.);
    let m = m * m * (3. - 2. * m);
    let reach = b.w / 2. * sin.abs() + H / 2. * cos.abs();
    let stand = H + tall * toss.level * spring(s, 0.03, 1.) - reach;
    Pose { x: H / 2. + (b.x + b.w / 2. - H / 2.) * k, y: (stand * (1. - m) + (b.y + H / 2.) * m).min(tall + H + 5. - reach), turn, out: s > 0., word: 0.7 + 0.3 * rest(s, 0.022, 0.35), down: go >= LAND }
}
fn plank(b: Bounds<Pixels>, p: &Pose, w: f32, h: f32, r: f32) -> Option<Path> {
    let (sin, cos) = (-p.turn).to_radians().sin_cos();
    let at = |x: f32, y: f32| point(b.left() + px(p.x + x * cos - y * sin), b.bottom() - px(p.y) + px(x * sin + y * cos));
    let (x, y) = (w / 2., h / 2.);
    let mut d = PathBuilder::fill();
    d.move_to(at(-x + r, -y));
    for (line, corner, end) in [((x - r, -y), (x, -y), (x, -y + r)), ((x, y - r), (x, y), (x - r, y)), ((-x + r, y), (-x, y), (-x, y - r)), ((-x, -y + r), (-x, -y), (-x + r, -y))] {
        d.line_to(at(line.0, line.1));
        d.curve_to(at(end.0, end.1), at(corner.0, corner.1));
    }
    d.close();
    d.build().ok()
}
/// What is written on a button, as pictures: text itself can't be turned.
#[derive(Clone)]
pub struct Word { pub path: SharedString, pub w: f32, pub icon: Option<SharedString> }
/// The buttons that are still moving. `edge` is the colour behind them, which keeps them apart where they overlap.
pub fn flying(spots: &[Spot], tosses: &[Toss; N], words: &[Word], tall: f32, ms: f32, (fill, edge, ink, dim): (Hsla, Hsla, Hsla, Hsla)) -> Vec<AnyElement> {
    #[cfg(feature = "testing")]
    { thread_local!(static LAST_AT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) }); let now = std::time::Instant::now(); if let Some(l) = LAST_AT.replace(Some(now)) { let d = (now - l).as_secs_f32() * 1000.; if d < 100. { log::info!("[brick] {d:.1} ms"); } } }
    let mut o = vec![];
    for (i, s) in spots.iter().enumerate() {
        let (p, w, word) = (pose(*s, &tosses[i], tall, ms), s.w, &words[i]);
        if !p.out || p.down { continue; }
        o.push(canvas(|_, _, _| {}, move |b, _, window, _| {
            if let Some(d) = plank(b, &p, w + 3., H + 3., 6.) { window.paint_path(d, edge); }
            if let Some(d) = plank(b, &p, w, H, 5.) { window.paint_path(d, fill); }
        }).absolute().inset_0().into_any_element());
        let (sin, cos) = p.turn.to_radians().sin_cos();
        let mut put = |path: SharedString, off: f32, w: f32, h: f32, c: Hsla| o.push(svg().path(path).absolute().left(px(p.x + off * cos - w / 2.)).bottom(px(p.y + off * sin - h / 2.)).w(px(w)).h(px(h)).text_color(c)
            .with_transformation(Transformation::rotate(radians(-p.turn.to_radians())).with_scaling(size(p.word, p.word))).into_any_element());
        let side = if word.icon.is_some() { 21. } else { 0. };
        // upright, the word sits at the upper end, where the button comes out first
        let up = ((w - word.w - side) / 2. - 6.).max(0.) * sin;
        if !word.path.is_empty() { put(word.path.clone(), side / 2. + up, word.w, 18., ink); }
        if let Some(icon) = &word.icon { put(icon.clone(), -word.w / 2. - 3.5 + up, 14., 14., dim); }
    }
    o
}
#[cfg(test)]
mod tests {
    use super::{air, block, pose, toss, ALL, H, N};
    const W: [f32; N] = [53., 61., 82., 66., 69., 53., 82.];
    #[test]
    fn one_block() {
        for (base, room) in [(240., 420.), (240., 330.), (150., 420.), (420., 900.), (420., 1000.)] {
            let (o, tall, over) = block(&W, base, room, room + 40.);
            assert_eq!(over > 0., o[5].y == 0.);
            assert_eq!(tall == 0., room == 1000.);
            let mut ends: Vec<(i32, f32)> = vec![];
            for s in &o { assert!(s.w >= 53.); match ends.iter_mut().find(|e| e.0 == s.y as i32) { Some(e) => e.1 = e.1.max(s.x + s.w), None => ends.push((s.y as i32, s.x + s.w)) } }
            if over > 0. { ends.iter_mut().find(|e| e.0 == 0).unwrap().1 = base + over; }
            assert!(ends.iter().all(|e| (e.1 - ends[0].1).abs() < 0.01), "{ends:?}");
            assert_eq!(tall, ends.iter().map(|e| e.0).max().unwrap() as f32);
        }
    }
    #[test]
    fn out_of_the_cross() {
        let mut seen = std::collections::HashSet::new();
        for seed in 0..40 {
            let room = [420., 330., 1000.][seed as usize % 3];
            let ((o, tall, _), l) = (block(&W, 240., room, room + 40.), toss(seed));
            assert!(air(tall, 0.) == 0. && (air(tall, ALL) - tall).abs() < 0.3);
            seen.insert(format!("{l:?}"));
            for (s, l) in o.iter().zip(&l) {
                assert!(!pose(*s, l, tall, l.at).out);
                let p = pose(*s, l, tall, l.at + 1.);
                assert!(p.out && p.x == H / 2. && p.turn.abs() == 90.);
                let mut last = p;
                for ms in l.at as i32 + 2..=ALL as i32 {
                    let p = pose(*s, l, tall, ms as f32);
                    let (sin, cos) = p.turn.to_radians().sin_cos();
                    // never into the text, and never a jump
                    assert!(p.y + s.w / 2. * sin.abs() + H / 2. * cos.abs() <= tall.max(40.) + H + 5.01, "{p:?}");
                    assert!((p.x - last.x).abs() < 4. && (p.y - last.y).abs() < 3. && (p.turn - last.turn).abs() < 2., "{last:?} {p:?}");
                    if tall == 0. { assert!(p.y + s.w / 2. * sin.abs() + H / 2. * cos.abs() <= H + air(tall, ms as f32) + 8., "{ms} {p:?}"); }
                    last = p;
                }
                let p = pose(*s, l, tall, ALL);
                assert!((p.x - s.x - s.w / 2.).abs() < 0.1 && (p.y - s.y - H / 2.).abs() < 0.1 && p.turn == 0. && p.word == 1. && p.down);
            }
        }
        assert_eq!(seen.len(), 40);
    }
}
