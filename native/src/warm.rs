// After a restart of the PC nothing is in memory yet: Claude then reads itself and the whole chat
// from the disk, which takes seconds for a chat of hundreds of MB. Reading the chats used last once,
// in the background, lets the system keep them in its file cache (which it gives up when memory is needed).
use std::{io::Read, path::{Path, PathBuf}, time::Instant};

const CHATS: usize = 6;
const MOST: u64 = 3 << 30;

/// The files that fit, in order; one that is too big is left out.
fn fitting(files: Vec<PathBuf>, most: u64) -> Vec<PathBuf> {
    let mut left = most;
    files.into_iter().filter(|p| match std::fs::metadata(p) { Ok(m) if m.is_file() && m.len() <= left => { left -= m.len(); true } _ => false }).collect()
}
fn touch(p: &Path, buf: &mut [u8]) -> u64 {
    let Ok(mut f) = std::fs::File::open(p) else { return 0 };
    let mut n = 0;
    while let Ok(k) = f.read(buf) { if k == 0 { break; } n += k as u64; }
    n
}
pub fn start() {
    let _ = std::thread::Builder::new().name("relay-warm".into()).spawn(|| {
        let mut files = vec![crate::util::home().join(".local").join("bin").join(if cfg!(windows) { "claude.exe" } else { "claude" })];
        let ids: Vec<String> = crate::m_db::read(|c| -> rusqlite::Result<Vec<String>> {
            c.prepare("SELECT c.sessionId FROM session_cache c LEFT JOIN session_meta m USING(sessionId) WHERE c.runtime = 'claude' AND COALESCE(m.archived, 0) = 0 ORDER BY c.modified DESC LIMIT ?1")?
                .query_map([CHATS as i64], |r| r.get(0))?.collect()
        }).unwrap_or_default();
        files.extend(ids.iter().filter_map(|id| crate::m_sessions::cached_session(id)).filter_map(|r| crate::m_terminal::transcript::claude_transcript_path(&r)));
        let (t, mut buf) = (Instant::now(), vec![0u8; 4 << 20]);
        let files = fitting(files, MOST);
        let read: u64 = files.iter().map(|f| touch(f, &mut buf)).sum();
        log::info!("[warm] {} files, {} MB in {} ms", files.len(), read >> 20, t.elapsed().as_millis());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skips_what_does_not_fit() {
        let d = std::env::temp_dir().join(format!("relay-warm-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = |n: &str, k: usize| { let p = d.join(n); std::fs::write(&p, vec![1u8; k]).unwrap(); p };
        let (a, b, c) = (f("a", 60), f("b", 80), f("c", 40));
        assert_eq!(fitting(vec![a.clone(), b, d.join("gone"), d.clone(), c.clone()], 100), [a.clone(), c]);
        assert_eq!(touch(&a, &mut [0; 16]), 60);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
