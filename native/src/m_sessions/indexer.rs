// Port of src/session-indexer.js: one background thread and one serialized queue for
// startup, reconciliation, title changes and filesystem events. A job's completion means
// its writes are committed. Only status and counts leave the thread.
use super::cache;
use crate::m_harnesses as harnesses;
use parking_lot::{Condvar, Mutex};
use std::collections::VecDeque;
use std::sync::mpsc;

enum Job {
    Index { folders: Option<Vec<String>>, force: bool },
    Titles(String),
}
struct Entry {
    key: String,
    job: Job,
    waiters: Vec<mpsc::Sender<()>>,
}
struct Q {
    pending: VecDeque<Entry>,
    current: Option<String>,
    initial_complete: bool,
    running: bool,
}
static Q: Mutex<Q> = Mutex::new(Q { pending: VecDeque::new(), current: None, initial_complete: false, running: false });
static CV: Condvar = Condvar::new();

pub fn initial_complete() -> bool {
    Q.lock().initial_complete
}

fn enqueue_locked(q: &mut Q, key: String, job: Job) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    if let Some(e) = q.pending.iter_mut().find(|e| e.key == key) {
        e.waiters.push(tx);
        return rx;
    }
    q.pending.push_back(Entry { key, job, waiters: vec![tx] });
    if !q.running {
        q.running = true;
        std::thread::Builder::new().name("relay-indexer".into()).spawn(worker).ok();
    }
    CV.notify_one();
    rx
}

/// A full forced pass (cold start).
pub fn populate() -> mpsc::Receiver<()> {
    let mut q = Q.lock();
    if q.current.as_deref() == Some("populate") {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        return rx;
    }
    enqueue_locked(&mut q, "populate".into(), Job::Index { folders: None, force: true })
}
/// Re-index the folders that changed since they were last indexed.
pub fn reconcile() -> mpsc::Receiver<()> {
    let mut q = Q.lock();
    let busy = matches!(q.current.as_deref(), Some("populate" | "reconcile")) || q.pending.iter().any(|e| e.key == "populate");
    if busy {
        let (tx, rx) = mpsc::channel();
        drop(tx);
        return rx;
    }
    enqueue_locked(&mut q, "reconcile".into(), Job::Index { folders: None, force: false })
}
pub fn folder(f: &str) -> mpsc::Receiver<()> {
    let mut q = Q.lock();
    enqueue_locked(&mut q, format!("folder:{f}"), Job::Index { folders: Some(vec![f.to_string()]), force: false })
}
pub fn titles(harness_id: &str) -> mpsc::Receiver<()> {
    let mut q = Q.lock();
    enqueue_locked(&mut q, format!("titles:{harness_id}"), Job::Titles(harness_id.to_string()))
}

fn worker() {
    loop {
        let entry = {
            let mut q = Q.lock();
            while q.pending.is_empty() {
                CV.wait(&mut q);
            }
            let e = q.pending.pop_front().unwrap();
            q.current = Some(e.key.clone());
            e
        };
        if entry.key == "populate" {
            super::send_status("Indexing sessions…", "active");
        }
        let mut reported = false;
        let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let job = &entry.job;
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match job {
            Job::Titles(id) => Ok(cache::IndexResult { count: 0, changed: cache::refresh_harness_titles(harnesses::get(id)) > 0 }),
            Job::Index { folders, force } => cache::index_folders(folders.clone(), *force, &mut |text: &str| {
                reported = true;
                if last.elapsed().as_millis() < 250 {
                    return;
                }
                last = std::time::Instant::now();
                super::send_status(text, "active");
            }),
        }))
        .unwrap_or_else(|p| Err(p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "indexing panicked".into())));
        {
            let mut q = Q.lock();
            q.current = None;
            if res.is_ok() && (entry.key == "populate" || entry.key == "reconcile") {
                q.initial_complete = true;
            }
        }
        match &res {
            Err(e) => log::error!("[indexer] {e}"),
            Ok(r) if r.changed => super::notify("sessions"),
            _ => {}
        }
        let changed = res.as_ref().map(|r| r.changed).unwrap_or(false);
        if res.is_err() || changed || reported || entry.key == "populate" {
            match &res {
                Err(e) => super::send_status(&format!("Indexing failed: {e}"), "error"),
                Ok(r) if r.count > 0 => super::send_status(&format!("Indexed {} sessions", r.count), "done"),
                Ok(_) => super::send_status("Sessions up to date", "done"),
            }
        }
        for w in entry.waiters {
            let _ = w.send(());
        }
    }
}
