// Port of src/terminal-activity.js: is a plain terminal running a command, or
// sitting at its prompt? From OSC 133 prompt marks when the shell sends them,
// else from the PTY's foreground process name (polled; not on Windows, where
// node-pty's `pty.process` is the console title rather than a process name).
//
// feed_data / feed_process / tick return Some(new busy value) on a change and
// None otherwise, so the caller only sends an event on a real transition.
use once_cell::sync::Lazy;
use regex::Regex;

pub const MIN_BUSY_MS: u64 = 300;
pub const MARK_GRACE_MS: u64 = 4000;
pub const BASELINE_QUIET_MS: u64 = 300;

static MARK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\x1b\]133;([A-D])(?:;[^\x07\x1b]*)?(?:\x07|\x1b\\)").unwrap());

/// Prompt marks in one chunk of PTY output, in order.
pub fn parse_prompt_marks(data: &str) -> Vec<char> {
    if !data.contains("\x1b]133;") {
        return vec![];
    }
    MARK_RE.captures_iter(data).filter_map(|c| c.get(1).and_then(|m| m.as_str().chars().next())).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Unknown,
    Marks,
    Poll,
    Off,
}

#[derive(Debug)]
pub struct Activity {
    shell_name: Option<String>,
    can_poll: bool,
    min_busy_ms: u64,
    mark_grace_ms: u64,
    baseline_quiet_ms: u64,
    started_at: u64,
    mode: Mode,
    baseline: Option<String>,
    baseline_learned: bool,
    last_data_at: u64,
    working: bool,
    working_since: u64,
    reported: bool,
}

impl Activity {
    pub fn new(shell_name: Option<String>, can_poll: bool, now: u64) -> Self {
        Activity {
            shell_name,
            can_poll,
            min_busy_ms: MIN_BUSY_MS,
            mark_grace_ms: MARK_GRACE_MS,
            baseline_quiet_ms: BASELINE_QUIET_MS,
            started_at: now,
            mode: Mode::Unknown,
            baseline: None,
            baseline_learned: false,
            last_data_at: now,
            working: false,
            working_since: 0,
            reported: false,
        }
    }

    fn set_working(&mut self, next: bool, now: u64) {
        if next == self.working {
            return;
        }
        self.working = next;
        if next {
            self.working_since = now;
        }
    }

    fn settle(&mut self, now: u64) -> Option<bool> {
        if self.mode == Mode::Unknown {
            if now.saturating_sub(self.started_at) < self.mark_grace_ms {
                return None;
            }
            self.mode = if self.can_poll { Mode::Poll } else { Mode::Off };
            if self.baseline.is_none() {
                if let Some(s) = &self.shell_name {
                    self.baseline = Some(s.clone());
                }
            }
        }
        if self.mode == Mode::Off {
            return None;
        }
        if self.working && !self.reported && now.saturating_sub(self.working_since) >= self.min_busy_ms {
            self.reported = true;
            return Some(true);
        }
        if !self.working && self.reported {
            self.reported = false;
            return Some(false);
        }
        None
    }

    pub fn feed_data(&mut self, data: &str, now: u64) -> Option<bool> {
        self.last_data_at = now;
        let marks = parse_prompt_marks(data);
        if !marks.is_empty() {
            if self.mode != Mode::Marks {
                self.mode = Mode::Marks;
                self.working = false;
            }
            for m in marks {
                self.set_working(m == 'C', now);
            }
        }
        self.settle(now)
    }

    pub fn feed_process(&mut self, name: Option<&str>, now: u64) -> Option<bool> {
        if matches!(self.mode, Mode::Marks | Mode::Off) {
            return None;
        }
        let Some(name) = name.filter(|n| !n.is_empty()) else { return self.settle(now) };
        if !self.baseline_learned {
            if now.saturating_sub(self.last_data_at) < self.baseline_quiet_ms {
                return self.settle(now);
            }
            self.baseline = Some(name.to_string());
            self.baseline_learned = true;
        }
        let differs = self.baseline.as_deref() != Some(name);
        self.set_working(differs, now);
        self.settle(now)
    }

    pub fn tick(&mut self, now: u64) -> Option<bool> {
        self.settle(now)
    }

    pub fn needs_poll(&self) -> bool {
        if matches!(self.mode, Mode::Marks | Mode::Off) {
            return false;
        }
        self.can_poll
    }

    pub fn state(&self) -> String {
        let mode = match self.mode {
            Mode::Unknown => "unknown",
            Mode::Marks => "marks",
            Mode::Poll => "poll",
            Mode::Off => "off",
        };
        format!(r#"{{"mode":"{mode}","baseline":{:?},"busy":{}}}"#, self.baseline, self.reported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks() {
        assert_eq!(parse_prompt_marks("a\x1b]133;A\x07b\x1b]133;C;ls -la\x1b\\"), vec!['A', 'C']);
        let mut a = Activity::new(Some("bash".into()), false, 0);
        assert_eq!(a.feed_data("\x1b]133;C\x07", 10), None); // below minBusyMs
        assert_eq!(a.tick(400), Some(true));
        assert_eq!(a.feed_data("\x1b]133;D\x07", 500), Some(false));
        assert!(!a.needs_poll());
    }

    #[test]
    fn poll() {
        let mut a = Activity::new(Some("bash".into()), true, 0);
        assert!(a.needs_poll());
        assert_eq!(a.feed_process(Some("bash"), 1000), None); // learns baseline (quiet since 0)
        assert_eq!(a.feed_process(Some("vim"), 4100), None); // grace over: poll mode, working since 4100
        assert_eq!(a.feed_process(Some("vim"), 4500), Some(true));
        assert_eq!(a.feed_process(Some("bash"), 4600), Some(false));
    }

    #[test]
    fn off_without_poll() {
        let mut a = Activity::new(None, false, 0);
        assert_eq!(a.tick(5000), None);
        assert!(!a.needs_poll());
        assert_eq!(a.feed_process(Some("x"), 6000), None);
    }
}
