//! What Model, Effort, Mode and Context open: the message box grows taller, and the choices rise into it, one under the other.
use super::bricks::{clock, rest, spring, BACK, GAP, LAND};
use std::time::{Duration, Instant};

/// They come up one after the other, this far apart.
const NEXT: f32 = 22.;
/// After this long nothing moves that you could see: folding in starts here, not with a pause.
const STILL: f32 = 300.;
/// How tall one is.
pub const ROW: f32 = 50.;

/// How far up from the row of buttons choice `i` of `n` lies.
pub fn spot(i: usize, n: usize) -> f32 { GAP + n.saturating_sub(i + 1) as f32 * (ROW + GAP) }
/// How much taller `n` of them make the box.
pub fn tall(n: usize) -> f32 { n as f32 * (ROW + GAP) }

/// The whole movement of `n` choices, in ms.
pub fn all(n: usize) -> f32 { LAND + NEXT * n.saturating_sub(1) as f32 }
/// Choice `i` on its way up to `y`, hidden below the edge at first.
pub fn pose(y: f32, i: usize, ms: f32) -> f32 { (y + ROW) * rest(ms - i as f32 * NEXT, 0.022, 0.74) - ROW }

/// How far the box is open. It can turn around, or change to another height, at any moment without a jump.
#[derive(Clone, Copy, Debug)]
pub struct Fold { pub open: bool, pub turn: u32, from: f32, base: f32, tall: f32, all: f32, at: Instant }
impl Fold {
    pub fn new() -> Self { Self { open: false, turn: 0, from: 0., base: 0., tall: 0., all: LAND, at: Instant::now() } }
    pub fn len(&self) -> Duration { Duration::from_millis(1 + if self.open { self.all - self.from } else { self.from / BACK }.max(0.) as u64) }
    pub fn moving(&self) -> bool { self.at.elapsed() < self.len() }
    /// The clock of the choices, `t` (0 to 1) of the way.
    pub fn ms(&self, t: f32) -> f32 { let t = t.clamp(0., 1.); if self.open { self.from + (self.all - self.from) * t } else { clock(false, self.from, t) } }
    pub fn height(&self, t: f32) -> f32 {
        let s = |ms: f32| spring(ms, 0.03, 0.85);
        let (now, was) = (s(self.ms(t)), s(self.from));
        if !self.open { return if t >= 1. || was <= 0. { 0. } else { (self.base * now / was).max(0.) }; }
        if t >= 1. || was >= 1. { return self.tall; }
        self.base + (self.tall - self.base) * (now - was) / (1. - was)
    }
    fn t(&self) -> f32 { self.at.elapsed().as_secs_f32() / self.len().as_secs_f32() }
    /// Opens or closes. `fresh`: other choices than before, they start from below.
    pub fn set(&mut self, open: bool, fresh: bool) {
        let t = self.t();
        (self.base, self.from) = (self.height(t), if fresh { 0. } else if open { self.ms(t) } else { self.ms(t).min(STILL) });
        (self.open, self.turn, self.at) = (open, self.turn + 1, Instant::now());
    }
    /// What `n` choices need.
    pub fn fit(&mut self, n: usize) { if self.open { (self.tall, self.all) = (tall(n), all(n)); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_under_the_other() {
        assert!(spot(4, 5) == GAP && spot(0, 5) + ROW == tall(5));
        for i in 0..5 {
            assert_eq!(pose(spot(i, 5), i, 0.), -ROW);
            assert_eq!(pose(spot(i, 5), i, all(5)), spot(i, 5));
        }
    }
    #[test]
    fn never_a_jump() {
        let mut f = Fold::new();
        f.set(true, true);
        f.fit(4);
        assert!(f.height(0.) == 0. && f.height(1.) == 224.);
        // turned around halfway, then to another height
        let back = |f: &mut Fold, ms: u64| f.at = Instant::now() - Duration::from_millis(ms);
        back(&mut f, 90);
        let was = f.height(f.t());
        f.set(false, false);
        assert!((f.height(0.) - was).abs() < 4. && f.height(1.) == 0.);
        f.set(true, false);
        f.fit(4);
        assert!((f.height(0.) - was).abs() < 8. && f.height(1.) == 224.);
        back(&mut f, 9000);
        f.set(true, true);
        f.fit(1);
        assert!(f.height(0.) == 224. && f.height(1.) == 56.);
        back(&mut f, 9000);
        f.set(false, false);
        assert!((f.height(0.) - 56.).abs() < 0.01 && f.height(1.) == 0.);
    }
}
