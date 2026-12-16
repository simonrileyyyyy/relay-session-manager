// Benchmarks on SYNTHETIC data only (never the user's own sessions). They are #[ignore]d so the
// normal test run stays quick; run them on a release build, one at a time:
//
//   cargo test --release perf_ -- --ignored --nocapture --test-threads=1
//
// The data is generated once into RELAY_BENCH_DIR (default: <temp>/relay-bench-v1) and reused:
//   claude/projects-big/C--bench-big/<BIG_ID>.jsonl   ~250 MB, ~1 MB image tool-result lines
//   claude/projects-many/C--bench-proj-NN/*.jsonl     60 folders, 500 sessions
//   claude/file-history/<BIG_ID>/...                   backups for the Files panel
//   work/                                              the big session's project (edited files)
//   home/.claude                                       a Claude home for get-memories (65 folders)
// benches/js/bench.js times the Electron app's code on the same files.
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const BIG_ID: &str = "bbbbbbbb-0000-4000-8000-000000000001";
const MARK: &str = "generated-v1";

/// Tiny deterministic PRNG (xorshift), so every run sees the same files.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

pub fn bench_dir() -> PathBuf {
    std::env::var_os("RELAY_BENCH_DIR").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("relay-bench-v1"))
}

fn uuid_n(kind: u64, n: u64) -> String {
    format!("{:08x}-0000-4000-8000-{:012x}", kind, n)
}

const WORDS: &[&str] = &["the", "session", "file", "relay", "tauri", "würfel", "naïve", "build", "café", "index", "transcript", "😀", "parse", "window", "offset", "line", "rust", "electron", "chat", "→"];
fn text(r: &mut Rng, words: usize) -> String {
    let mut s = String::with_capacity(words * 7);
    for i in 0..words {
        if i > 0 {
            s.push(if r.below(12) == 0 { '\n' } else { ' ' });
        }
        s.push_str(WORDS[r.below(WORDS.len() as u64) as usize]);
    }
    s
}
fn b64(r: &mut Rng, bytes: usize) -> String {
    use base64::Engine;
    let raw: Vec<u8> = (0..bytes).map(|_| r.next() as u8).collect();
    base64::engine::general_purpose::STANDARD.encode(raw)
}

struct Gen<'a> {
    out: std::io::BufWriter<std::fs::File>,
    r: Rng,
    parent: Option<String>,
    n: u64,
    kind: u64,
    cwd: String,
    img: &'a str,
    ts: u64,
}
impl Gen<'_> {
    fn id(&mut self) -> String {
        self.n += 1;
        uuid_n(self.kind, self.n)
    }
    fn ts(&mut self) -> String {
        self.ts += 1500;
        crate::m_harnesses::io::iso_ms(1_767_225_600_000.0 + self.ts as f64)
    }
    fn put(&mut self, mut v: Value, chained: bool) -> String {
        let id = self.id();
        if chained {
            v["uuid"] = json!(id);
            v["parentUuid"] = json!(self.parent);
            v["cwd"] = json!(self.cwd);
            v["sessionId"] = json!("x");
            v["timestamp"] = json!(self.ts());
            self.parent = Some(id.clone());
        }
        let mut s = serde_json::to_vec(&v).unwrap();
        s.push(b'\n');
        self.out.write_all(&s).unwrap();
        id
    }
    fn prompt(&mut self, words: usize, pasted_image: bool) {
        let t = text(&mut self.r, words);
        let content = if pasted_image {
            json!([{ "type": "text", "text": t }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": &self.img[..300_000] } }])
        } else {
            json!(t)
        };
        self.put(json!({ "type": "user", "message": { "role": "user", "content": content }, "permissionMode": "default" }), true);
    }
    fn assistant_text(&mut self, words: usize) {
        let t = text(&mut self.r, words);
        self.put(json!({ "type": "assistant", "message": { "model": "claude-x", "role": "assistant", "content": [{ "type": "text", "text": t }],
            "usage": { "input_tokens": 3, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 20000, "output_tokens": 50 } } }), true);
    }
    fn tool(&mut self, name: &str, input: Value) -> String {
        let tid = format!("toolu_{}", self.n + 1000);
        self.put(json!({ "type": "assistant", "message": { "model": "claude-x", "role": "assistant", "content": [{ "type": "tool_use", "id": tid, "name": name, "input": input }],
            "usage": { "input_tokens": 3, "cache_read_input_tokens": 20000 } } }), true);
        tid
    }
    fn result(&mut self, tid: &str, content: Value) {
        self.put(json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": tid, "content": content }] } }), true);
    }
    fn image_result(&mut self, tid: &str, k: usize) {
        // ~1 MB of base64 (a screenshot), shifted so no two lines are identical
        let off = (k * 7919) % 1000;
        let data = &self.img[off..off + 1_000_000];
        self.result(tid, json!([{ "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": data } }, { "type": "text", "text": "screenshot" }]));
    }
    fn snapshot(&mut self, files: &[(String, Option<String>, u64)]) {
        let mut tb = serde_json::Map::new();
        for (p, b, v) in files {
            tb.insert(p.clone(), json!({ "backupFileName": b, "version": v, "backupTime": "2026-01-01T00:00:00.000Z" }));
        }
        let mid = self.id();
        self.put(json!({ "type": "file-history-snapshot", "messageId": mid, "snapshot": { "messageId": mid, "trackedFileBackups": tb, "timestamp": "2026-01-01T00:00:00.000Z" }, "isSnapshotUpdate": true }), false);
    }
    fn duration(&mut self) {
        let ms = 1000 + self.r.below(90_000);
        self.put(json!({ "type": "system", "subtype": "turn_duration", "durationMs": ms }), true);
    }
    /// One ordinary turn: a prompt, some reading, an edit, maybe a new file, maybe screenshots.
    fn turn(&mut self, i: u64, images: usize, work: &Path) {
        let w = 20 + self.r.below(200) as usize;

        self.prompt(w, i % 97 == 5);
        let w = 30 + self.r.below(150) as usize;

        self.assistant_text(w);
        let rd = self.tool("Read", json!({ "file_path": format!("{}\\src\\f{}.rs", self.cwd, i % 40) }));
        let w = 300 + self.r.below(800) as usize;
        let body = text(&mut self.r, w);
        self.result(&rd, json!(body));
        for k in 0..images {
            let t = self.tool("mcp__browser__screenshot", json!({ "tabId": 1 }));
            self.image_result(&t, (i as usize) * 31 + k);
        }
        let f = format!("{}\\src\\f{}.rs", self.cwd, i % 40);
        let o = text(&mut self.r, 8);
        let n = text(&mut self.r, 12);
        let e = self.tool("Edit", json!({ "file_path": f, "old_string": o, "new_string": n }));
        self.result(&e, json!(format!("The file {f} has been updated successfully.")));
        if i % 5 == 0 {
            let nf = format!("src/new{i}.rs");
            let c = text(&mut self.r, 60);
            let w = self.tool("Write", json!({ "file_path": format!("{}\\{}", self.cwd, nf.replace('/', "\\")), "content": c }));
            self.result(&w, json!(format!("File created successfully at: {}\\{}", self.cwd, nf.replace('/', "\\"))));
        }
        let backup = if i % 3 == 0 { Some(format!("{}@v1", &format!("{:016x}", i % 40))) } else { None };
        let _ = work;
        self.snapshot(&[(f, backup, 1)]);
        let w = 20 + self.r.below(80) as usize;

        self.assistant_text(w);
        self.duration();
    }
}

fn write_work(work: &Path) {
    std::fs::create_dir_all(work.join("src")).unwrap();
    let mut r = Rng(42);
    for i in 0..40 {
        std::fs::write(work.join("src").join(format!("f{i}.rs")), text(&mut r, 400)).unwrap();
    }
    for i in (0..2000).step_by(5) {
        if i % 10 == 0 {
            std::fs::write(work.join("src").join(format!("new{i}.rs")), text(&mut r, 60)).unwrap();
        }
    }
}

fn big_transcript(dir: &Path, img: &str, cwd: &str, work: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(format!("{BIG_ID}.jsonl"));
    let f = std::fs::File::create(&p).unwrap();
    let mut g = Gen { out: std::io::BufWriter::with_capacity(1 << 20, f), r: Rng(7), parent: None, n: 0, kind: 0xb1, cwd: cwd.into(), img, ts: 0 };
    g.put(json!({ "type": "summary", "summary": "Synthetic benchmark session", "leafUuid": "x" }), false);
    let mut i = 0u64;
    // the body: ~205 MB, a screenshot every other turn and a burst now and then
    loop {
        let images = if i % 2 == 0 { 1 } else { 0 } + if i % 50 == 49 { 8 } else { 0 };
        g.turn(i, images, work);
        i += 1;
        g.out.flush().unwrap();
        if std::fs::metadata(&p).unwrap().len() > 205 * 1024 * 1024 {
            break;
        }
    }
    // the tail: three long screenshot-heavy turns, so the first open must grow to 48 MB
    for _ in 0..3 {
        g.turn(i, 14, work);
        i += 1;
    }
    g.prompt(40, false);
    g.assistant_text(200);
    g.out.flush().unwrap();
    p
}

fn small_transcript(p: &Path, seed: u64, img: &str, cwd: &str) {
    let f = std::fs::File::create(p).unwrap();
    let mut g = Gen { out: std::io::BufWriter::with_capacity(1 << 18, f), r: Rng(seed * 2654435761 + 1), parent: None, n: 0, kind: seed, cwd: cwd.into(), img, ts: seed * 1000 };
    g.put(json!({ "type": "file-history-snapshot", "messageId": "m", "snapshot": { "trackedFileBackups": {} }, "isSnapshotUpdate": false }), false);
    let turns = 3 + g.r.below(60);
    let with_images = seed % 10 == 3;
    for i in 0..turns {
        let w = 10 + g.r.below(120) as usize;

        g.prompt(w, false);
        let w = 20 + g.r.below(300) as usize;

        g.assistant_text(w);
        let rd = g.tool("Read", json!({ "file_path": format!("{cwd}\\a{i}.txt") }));
        let w = 100 + g.r.below(1500) as usize;
        let body = text(&mut g.r, w);
        g.result(&rd, json!(body));
        if with_images && i % 4 == 0 {
            let t = g.tool("mcp__browser__screenshot", json!({}));
            g.image_result(&t, (seed + i) as usize);
        }
        let w = 10 + g.r.below(100) as usize;

        g.assistant_text(w);
        g.duration();
    }
    if seed % 7 == 0 {
        g.put(json!({ "type": "custom-title", "customTitle": format!("Custom {seed}"), "sessionId": "x" }), false);
    }
    g.out.flush().unwrap();
}

/// Generate the data set once (a few seconds); later runs reuse it.
pub fn ensure_data() -> PathBuf {
    let root = bench_dir();
    if root.join(MARK).exists() {
        return root;
    }
    let t = Instant::now();
    let _ = std::fs::remove_dir_all(&root);
    let claude = root.join("claude");
    let work = root.join("work");
    write_work(&work);
    let cwd = work.to_string_lossy().into_owned();
    let img = b64(&mut Rng(99), 760_000); // ~1.01 MB of base64
    big_transcript(&claude.join("projects-big").join("C--bench-big"), &img, &cwd, &work);
    // backups for the Files panel: named after a hash of the path, like Claude Code's
    let hist = claude.join("file-history").join(BIG_ID);
    std::fs::create_dir_all(&hist).unwrap();
    let mut r = Rng(5);
    for i in 0..40 {
        if i % 3 != 0 {
            std::fs::write(hist.join(format!("{:016x}@v1", i)), text(&mut r, 380)).unwrap();
        }
    }
    let many = claude.join("projects-many");
    for k in 0..500u64 {
        let folder = many.join(format!("C--bench-proj-{:02}", k % 60));
        std::fs::create_dir_all(&folder).unwrap();
        let pcwd = format!("C:\\bench\\proj-{:02}", k % 60);
        small_transcript(&folder.join(format!("{}.jsonl", uuid_n(0xa0, k))), k + 1, &img, &pcwd);
    }
    // a Claude home for get-memories: 65 project folders, each with a transcript or two whose
    // cwd points at a project root holding CLAUDE.md files
    let home = root.join("home").join(".claude");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("CLAUDE.md"), "# Global\n- be brief\n").unwrap();
    for k in 0..65u64 {
        let proot = root.join("roots").join(format!("p{k}"));
        std::fs::create_dir_all(proot.join(".claude").join("commands")).unwrap();
        if k % 2 == 0 {
            std::fs::write(proot.join("CLAUDE.md"), format!("# Project {k}\n{}", text(&mut r, 300))).unwrap();
        }
        if k % 5 == 0 {
            std::fs::write(proot.join(".claude").join("commands").join("go.md"), "go").unwrap();
        }
        let pf = home.join("projects").join(format!("C--roots-p{k}"));
        std::fs::create_dir_all(pf.join("memory")).unwrap();
        if k % 3 == 0 {
            std::fs::write(pf.join("memory").join("MEMORY.md"), format!("- {}", text(&mut r, 120))).unwrap();
        }
        // the first transcript opens with a large snapshot line, as long sessions do
        small_transcript(&pf.join(format!("{}.jsonl", uuid_n(0xc0, k))), 1000 + k, &img, &proot.to_string_lossy());
        if k % 4 == 0 {
            small_transcript(&pf.join(format!("{}.jsonl", uuid_n(0xc1, k))), 2000 + k, &img, &proot.to_string_lossy());
        }
    }
    std::fs::write(root.join(MARK), "").unwrap();
    eprintln!("[bench] generated synthetic data in {:?} ({} ms)", root, t.elapsed().as_millis());
    root
}

pub fn time<T>(label: &str, runs: usize, mut f: impl FnMut() -> T) -> (f64, T) {
    let mut best = f64::MAX;
    let mut last = None;
    for _ in 0..runs {
        let t = Instant::now();
        let v = f();
        best = best.min(t.elapsed().as_secs_f64() * 1e3);
        last = Some(v);
    }
    eprintln!("[bench] {label}: {best:.1} ms (best of {runs})");
    (best, last.unwrap())
}

/// Point the Claude paths at the synthetic data (after the test setup made the database).
fn use_projects(sub: &str) -> PathBuf {
    let _ = crate::m_sessions::tests::setup();
    let root = ensure_data();
    let set = |k: &str, v: PathBuf| unsafe { std::env::set_var(k, v) };
    set("RELAY_CLAUDE_HOME", root.join("claude"));
    set("RELAY_CLAUDE_PROJECTS_DIR", root.join("claude").join(sub));
    root
}

fn file_digest(v: &Value) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(serde_json::to_vec(v).unwrap()))[..16].to_string()
}

#[test]
#[ignore]
fn perf_session_changes() {
    let root = use_projects("projects-big");
    crate::m_sessions::cache::index_folders(Some(vec!["C--bench-big".into()]), true, &mut |_| {}).unwrap();
    let (cold, r) = time("rl-session-changes, first call (250 MB)", 3, || {
        crate::m_transcript::test_reset_changes();
        crate::m_transcript::session_changes(BIG_ID)
    });
    let (warm, _) = time("rl-session-changes, repeat call (nothing appended)", 5, || crate::m_transcript::session_changes(BIG_ID));
    eprintln!("[bench] files={} last={} digest={}", r["files"].as_array().map(|a| a.len()).unwrap_or(0), r["last"], file_digest(&r));
    let _ = (cold, warm, root);
}

#[test]
#[ignore]
fn perf_cl_transcript() {
    let _ = use_projects("projects-big");
    crate::m_sessions::cache::index_folders(Some(vec!["C--bench-big".into()]), true, &mut |_| {}).unwrap();
    let (_, r) = time("cl-transcript, first open (250 MB file)", 3, || {
        crate::m_transcript::test_reset_file_cache();
        crate::m_transcript::cl_transcript(&json!(BIG_ID), &json!(0))
    });
    let off = r["offset"].clone();
    eprintln!("[bench] records={} start={} offset={} digest={}", r["records"].as_array().unwrap().len(), r["start"], off, file_digest(&r));
    time("cl-transcript, poll at end (nothing new)", 5, || crate::m_transcript::cl_transcript(&json!(BIG_ID), &off));
    let (_, b) = time("cl-transcript-before (older page)", 3, || crate::m_transcript::cl_transcript_before(&json!(BIG_ID), &r["start"]));
    eprintln!("[bench] before: records={} start={} digest={}", b["records"].as_array().unwrap().len(), b["start"], file_digest(&b));
}

#[test]
#[ignore]
fn perf_index_sessions() {
    let root = use_projects("projects-many");
    let many = root.join("claude").join("projects-many");
    let (_, r) = time("index 60 folders / 500 sessions (forced, cold DB rows)", 1, || crate::m_sessions::cache::index_folders(None, true, &mut |_| {}).unwrap());
    eprintln!("[bench] indexed {}", r.count);
    time("reconcile, nothing changed", 3, || crate::m_sessions::cache::index_folders(None, false, &mut |_| {}).unwrap().count);
    // append one turn to 50 sessions, then reconcile (the incremental indexedBytes path)
    let mut files: Vec<PathBuf> = vec![];
    for k in (0..500u64).step_by(10) {
        files.push(many.join(format!("C--bench-proj-{:02}", k % 60)).join(format!("{}.jsonl", uuid_n(0xa0, k))));
    }
    let originals: Vec<Vec<u8>> = files.iter().map(|f| std::fs::read(f).unwrap()).collect();
    std::thread::sleep(std::time::Duration::from_millis(30));
    for f in &files {
        let mut o = std::fs::OpenOptions::new().append(true).open(f).unwrap();
        o.write_all(format!("{}\n", json!({ "type": "user", "uuid": "app", "message": { "role": "user", "content": "appended prompt" }, "timestamp": "2026-02-01T00:00:00.000Z" })).as_bytes()).unwrap();
    }
    time("reconcile after appending to 50 sessions", 1, || crate::m_sessions::cache::index_folders(None, false, &mut |_| {}).unwrap().count);
    let (_, p) = time("get-projects (build_projects, 500 sessions)", 5, || crate::m_sessions::cache::build_projects(false));
    eprintln!("[bench] projects={} digest={}", p.len(), file_digest(&json!(p)));
    for (f, o) in files.iter().zip(originals) {
        std::fs::write(f, o).unwrap();
    }
    // reading every transcript once, without the database (the reader alone)
    let all: Vec<(String, String)> = std::fs::read_dir(&many).unwrap().flatten().flat_map(|d| {
        let folder = d.file_name().to_string_lossy().into_owned();
        std::fs::read_dir(d.path()).unwrap().flatten().map(move |f| (f.path().to_string_lossy().into_owned(), folder.clone())).collect::<Vec<_>>()
    }).collect();
    let total: u64 = all.iter().map(|(f, _)| std::fs::metadata(f).unwrap().len()).sum();
    let (_, n) = time(&format!("read_claude_file x{} ({} MB), sequential", all.len(), total >> 20), 3, || {
        all.iter().filter(|(f, d)| crate::m_harnesses::claude::read_claude_file(f, d, None, None).is_some()).count()
    });
    eprintln!("[bench] read {n}");
    let big = root.join("claude").join("projects-big").join("C--bench-big").join(format!("{BIG_ID}.jsonl"));
    time("read_claude_file on the 250 MB transcript", 3, || crate::m_harnesses::claude::read_claude_file(&big.to_string_lossy(), "C--bench-big", None, None).map(|s| s.message_count));
}

#[test]
#[ignore]
fn perf_memories() {
    let root = use_projects("projects-many");
    let home = root.join("home").join(".claude");
    let hidden = std::collections::HashSet::new();
    let (_, (v, e)) = time("get-memories: scan (65 folders)", 5, || crate::m_extras::notes::test_memories(&home, &hidden));
    eprintln!("[bench] projects={} entries={} digest={}", v["projects"].as_array().unwrap().len(), e, file_digest(&v));
    time("get-memories: full (scan + search index)", 5, || crate::m_extras::notes::test_get_memories(&home));
}

#[test]
#[ignore]
fn perf_terminal_output() {
    use crate::m_terminal::output::Utf8Stream;
    // 64 MB of typical TUI output (ANSI, box drawing, emoji), read in 4 KB pieces
    let mut r = Rng(3);
    let mut s = String::new();
    while s.len() < 64 << 20 {
        s.push_str("\x1b[38;5;214m");
        s.push_str(&text(&mut r, 20));
        s.push_str(" │ ─── ✓ \x1b[0m\r\n");
    }
    let b = s.as_bytes();
    let (_, n) = time("Utf8Stream: decode 64 MB in 4 KB reads", 3, || {
        let mut d = Utf8Stream::default();
        let mut n = 0;
        for c in b.chunks(4096) {
            n += d.push(c).len();
        }
        n
    });
    assert_eq!(n, b.len());
    time("terminal-data event payload x16384 (64 KB batches)", 3, || {
        let mut n = 0;
        for c in s.as_bytes().chunks(64 * 1024) {
            let c = std::str::from_utf8(c).unwrap_or("");
            n += crate::m_terminal::output::test_payload_len("11111111-2222-3333-4444-555555555555", c);
        }
        n
    });
}

#[test]
#[ignore]
fn perf_reconcile_parts() {
    let _ = use_projects("projects-many");
    crate::m_sessions::cache::index_folders(None, false, &mut |_| {}).unwrap();
    time("reconcile (no change)", 5, || crate::m_sessions::cache::index_folders(None, false, &mut |_| {}).unwrap().count);
    time("list_all_folders", 5, || crate::m_sessions::cache::list_all_folders_of(&crate::m_harnesses::available_harnesses()).len());
    time("available_harnesses", 5, || crate::m_harnesses::available_harnesses().len());
    time("disabled_ids", 5, || crate::m_sessions::cache::disabled_ids().len());
    let folders = crate::m_sessions::cache::list_all_folders_of(&crate::m_harnesses::available_harnesses());
    time("folder_index_mtime x60", 5, || folders.iter().map(|f| crate::m_sessions::cache::folder_index_mtime(&crate::m_sessions::cache::resolve_folder_path(f))).sum::<f64>());
    time("refresh_harness_titles (all)", 5, || crate::m_harnesses::available_harnesses().into_iter().map(|h| crate::m_sessions::cache::refresh_harness_titles(h)).sum::<usize>());
}
