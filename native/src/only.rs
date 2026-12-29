//! Relay is open once. Two of them would each continue the same sessions, and only one can have a session.
//! The open one holds a lock on a file, which the system lets go of when it ends, however it ends. Another start
//! leaves a note beside it, which the open one answers by coming to the front.
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn note(dir: &Path) -> PathBuf { dir.join("relay.show") }
/// The lock, or `None` while another Relay has it. Where files can't be locked Relay opens as it always did.
fn lock(dir: &Path) -> Option<Option<File>> {
    let f = match File::options().create(true).truncate(false).write(true).open(dir.join("relay.lock")) { Ok(f) => f, Err(e) => { log::warn!("[only] {e}"); return Some(None) } };
    match f.try_lock() {
        Ok(()) => Some(Some(f)),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(e)) => { log::warn!("[only] {e}"); Some(None) }
    }
}
#[derive(Debug)]
pub enum Start { First(#[allow(dead_code)] Option<File>), Shown, Stuck }
/// Whether this is the only Relay. Keep what `First` holds for as long as Relay is open.
fn start(dir: &Path, wait: Duration) -> Start {
    let from = Instant::now();
    let mut asked = false;
    loop {
        if let Some(l) = lock(dir) { let _ = std::fs::remove_file(note(dir)); return Start::First(l); }
        if !asked { asked = std::fs::write(note(dir), b"").is_ok(); }
        else if !note(dir).exists() { return Start::Shown; }
        // one that is closing lets go of the lock in a moment
        if from.elapsed() > wait { let _ = std::fs::remove_file(note(dir)); return Start::Stuck; }
        std::thread::sleep(Duration::from_millis(50));
    }
}
pub fn first() -> Option<Option<File>> {
    // the window may only come to the front if the program you just started lets it
    #[cfg(windows)]
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX); }
    match start(&crate::util::data_dir(), Duration::from_secs(20)) {
        Start::First(l) => Some(l),
        Start::Shown => { log::info!("[only] Relay is open already, showing it"); None }
        Start::Stuck => {
            log::warn!("[only] Relay is open already and does not answer");
            if std::env::var_os("RELAY_TEST").is_none() { rfd::MessageDialog::new().set_title("Relay").set_description("Relay is already open, but it does not answer. Wait a moment, or close it and start it again.").show(); }
            None
        }
    }
}
/// Somebody started Relay again: true once.
pub fn asked() -> bool { let n = note(&crate::util::data_dir()); n.exists() && std::fs::remove_file(n).is_ok() }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opens_once() {
        let d = std::env::temp_dir().join(format!("relay-only-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ms = Duration::from_millis;
        let Start::First(held) = start(&d, ms(0)) else { panic!() };
        assert!(held.is_some());
        assert!(matches!(start(&d, ms(120)), Start::Stuck) && !note(&d).exists());
        // the open one answers
        let d2 = d.clone();
        let t = std::thread::spawn(move || start(&d2, ms(5000)));
        while !note(&d).exists() { std::thread::sleep(ms(5)); }
        std::fs::remove_file(note(&d)).unwrap();
        assert!(matches!(t.join().unwrap(), Start::Shown));
        // the open one was just closing
        let d2 = d.clone();
        let t = std::thread::spawn(move || start(&d2, ms(5000)));
        while !note(&d).exists() { std::thread::sleep(ms(5)); }
        drop(held);
        assert!(matches!(t.join().unwrap(), Start::First(Some(_))) && !note(&d).exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
