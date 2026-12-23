//! Where you have been, for the two buttons at the side of a mouse: back and forward, as in a browser.
pub struct Trail<T> { list: Vec<T>, at: usize }
impl<T> Default for Trail<T> { fn default() -> Self { Self { list: vec![], at: 0 } } }
impl<T: PartialEq + Clone> Trail<T> {
    /// You are at `now`. If that is news, what was ahead is gone.
    pub fn seen(&mut self, now: &T) {
        if self.list.get(self.at) == Some(now) { return; }
        self.list.truncate(self.at + 1);
        self.list.push(now.clone());
        if self.list.len() > 100 { self.list.remove(0); }
        self.at = self.list.len() - 1;
    }
    /// The nearest place before or after this one that is still there.
    pub fn go(&mut self, back: bool, there: impl Fn(&T) -> bool) -> Option<T> {
        let here = self.list.get(self.at)?.clone();
        let ok = |i: &usize| self.list[*i] != here && there(&self.list[*i]);
        self.at = if back { (0..self.at).rev().find(ok) } else { (self.at + 1..self.list.len()).find(ok) }?;
        Some(self.list[self.at].clone())
    }
    pub fn each(&mut self, f: impl FnMut(&mut T)) { self.list.iter_mut().for_each(f); }
}

#[cfg(test)]
mod tests {
    use super::Trail;
    #[test]
    fn back_and_forward() {
        let mut t = Trail::default();
        assert_eq!(t.go(true, |_| true), None);
        for x in ["a", "a", "b", "c"] { t.seen(&x); }
        assert_eq!((t.go(false, |_| true), t.go(true, |_| true), t.go(true, |_| true), t.go(true, |_| true)), (None, Some("b"), Some("a"), None));
        // going there is not news, going elsewhere is
        t.seen(&"a");
        assert_eq!(t.go(false, |_| true), Some("b"));
        t.seen(&"b"); t.seen(&"d");
        assert_eq!((t.go(false, |_| true), t.go(true, |x| *x != "b"), t.go(false, |x| *x != "b")), (None, Some("a"), Some("d")));
        for i in 0..300 { t.seen(if i % 2 == 0 { &"x" } else { &"y" }); }
        assert!(t.list.len() == 100 && t.go(true, |_| true) == Some("x"));
    }
}
