// PTY output plumbing: UTF-8 decoding across read boundaries, and batching of
// terminal-data so a busy session sends one event per few milliseconds instead
// of one per read.
use parking_lot::{Condvar, Mutex};
#[cfg(test)]
use serde_json::json;
use std::time::{Duration, Instant};

/// How long output is gathered before it is sent, and how much is sent at once at most.
pub const BATCH_WINDOW: Duration = Duration::from_millis(8);
pub const BATCH_MAX_BYTES: usize = 64 * 1024;

/// Decodes a byte stream that may split a UTF-8 sequence across reads.
/// Invalid bytes become U+FFFD, as Node's StringDecoder does.
#[derive(Default)]
pub struct Utf8Stream {
    carry: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        let owned;
        let input: &[u8] = if self.carry.is_empty() {
            bytes
        } else {
            self.carry.extend_from_slice(bytes);
            owned = std::mem::take(&mut self.carry);
            &owned
        };
        let mut out = String::with_capacity(input.len());
        let mut rest = input;
        loop {
            match std::str::from_utf8(rest) {
                Ok(s) => {
                    out.push_str(s);
                    break;
                }
                Err(e) => {
                    let good = e.valid_up_to();
                    // SAFETY-free: from_utf8 said this prefix is valid
                    out.push_str(std::str::from_utf8(&rest[..good]).unwrap_or(""));
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{FFFD}');
                            rest = &rest[good + n..];
                        }
                        None => {
                            // an incomplete sequence at the end: keep it for the next read
                            self.carry = rest[good..].to_vec();
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// End of stream: whatever is left over is not valid UTF-8.
    pub fn finish(&mut self) -> String {
        if self.carry.is_empty() {
            String::new()
        } else {
            self.carry.clear();
            "\u{FFFD}".into()
        }
    }
}

#[derive(Default)]
struct Q {
    id: String,
    data: String,
    since: Option<Instant>,
    closed: bool,
}

/// One session's not-yet-sent output. A flusher thread sends it BATCH_WINDOW
/// after the first byte arrived, or at once when it grows past BATCH_MAX_BYTES.
/// Every send happens under the queue lock, so nothing can be sent out of order
/// (see `with_locked`, which open-terminal's reattach uses to replay the buffer).
#[derive(Default)]
pub struct OutQueue {
    q: Mutex<Q>,
    cv: Condvar,
}

/// terminal-data: serialized straight from the borrowed text (the same JSON array as
/// `json!([id, data])`, without first copying up to 64 KB into a Value).
#[cfg(not(test))]
fn emit_data(id: &str, data: &str) {
    crate::util::emit("terminal-data", (id, data));
}
#[cfg(test)]
fn emit_data(id: &str, data: &str) {
    super::send("terminal-data", json!([id, data]));
}

impl OutQueue {
    pub fn push(&self, id: &str, data: &str) {
        if data.is_empty() {
            return;
        }
        let mut q = self.q.lock();
        if q.closed {
            emit_data(id, data);
            return;
        }
        if !q.data.is_empty() && q.id != id {
            // the session was re-keyed: what was gathered goes out under the old id first
            let old = std::mem::take(&mut q.data);
            emit_data(&q.id, &old);
            q.since = None;
        }
        if q.id != id {
            q.id = id.to_string();
        }
        let was_empty = q.data.is_empty();
        q.data.push_str(data);
        if was_empty {
            q.since = Some(Instant::now());
            self.cv.notify_one();
        } else if q.data.len() >= BATCH_MAX_BYTES {
            self.cv.notify_one();
        }
    }

    /// Run `f` with the queue locked, after dropping anything not yet sent.
    pub fn discard_and_with<T>(&self, f: impl FnOnce() -> T) -> T {
        let mut q = self.q.lock();
        q.data.clear();
        q.since = None;
        f()
    }

    /// Send what is left now and stop the flusher; later pushes go straight out.
    pub fn close(&self) {
        let mut q = self.q.lock();
        if !q.data.is_empty() {
            let d = std::mem::take(&mut q.data);
            emit_data(&q.id, &d);
        }
        q.closed = true;
        self.cv.notify_all();
    }

    /// The flusher thread's body.
    pub fn run_flusher(&self) {
        let mut q = self.q.lock();
        loop {
            while q.data.is_empty() && !q.closed {
                self.cv.wait(&mut q);
            }
            if q.closed {
                return;
            }
            let deadline = q.since.unwrap_or_else(Instant::now) + BATCH_WINDOW;
            while !q.closed && !q.data.is_empty() && q.data.len() < BATCH_MAX_BYTES {
                if self.cv.wait_until(&mut q, deadline).timed_out() {
                    break;
                }
            }
            if q.data.is_empty() {
                continue;
            }
            let d = std::mem::take(&mut q.data);
            q.since = None;
            emit_data(&q.id, &d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_split_across_reads() {
        let text = "héllo → 世界 🎉!";
        let bytes = text.as_bytes();
        // every split point, including inside multi-byte sequences
        for cut in 0..=bytes.len() {
            let mut d = Utf8Stream::default();
            let mut s = d.push(&bytes[..cut]);
            s.push_str(&d.push(&bytes[cut..]));
            s.push_str(&d.finish());
            assert_eq!(s, text, "cut at {cut}");
        }
        // one byte at a time
        let mut d = Utf8Stream::default();
        let s: String = bytes.iter().map(|b| d.push(std::slice::from_ref(b))).collect();
        assert_eq!(s, text);
    }

    #[test]
    fn utf8_invalid_bytes() {
        let mut d = Utf8Stream::default();
        assert_eq!(d.push(b"a\xffb"), "a\u{FFFD}b");
        assert_eq!(d.push(b"\xe4\xb8"), "");
        assert_eq!(d.finish(), "\u{FFFD}");
        assert_eq!(d.push(b"\xe4\xb8x"), "\u{FFFD}x");
    }
}

/// What one terminal-data event costs to build and serialize (benchmarks).
#[cfg(test)]
pub(crate) fn test_payload_len(id: &str, data: &str) -> usize {
    let s = serde_json::to_string(&(id, data)).unwrap();
    debug_assert_eq!(s, serde_json::to_string(&json!([id, data])).unwrap());
    s.len()
}
