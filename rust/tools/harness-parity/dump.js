// Runs the Electron app's harness modules (src/harnesses/*.js of the original
// Relay) on the synthetic data in src/m_harnesses/testdata/parity and records
// what they return, as the expected output of the Rust parity test
// (src/m_harnesses/parity_tests.rs).
//
//   node tools/harness-parity/dump.js golden [path-to-session-manager]
//       writes src/m_harnesses/testdata/parity/expected.json
//
// Each scenario runs in its own node process with every agent home pointed into
// a temporary copy of the test data (and PATH cut down to the system folder), so
// no real agent data is ever read. Nothing here starts an agent CLI: Amp's CLI
// is replaced by testdata/parity/full/amp/bin/amp.cmd, which prints fixture files.
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const Module = require('module');
const { spawnSync } = require('child_process');

const HERE = __dirname;
const DATA = path.join(HERE, '..', '..', 'src', 'm_harnesses', 'testdata', 'parity');
// 0.6 ms past the second (lands exactly on a 100 ns tick through libuv's utime):
// Node's stat.mtime rounds that up, new Date(stat.mtimeMs) does not
const FIXED_MTIME = 1796040000.0006; // seconds, 2026-11-30T12:00:00.0006Z

// ---------- shared with the Rust side (keep in step with parity_tests.rs) ----------

const IDS = ['codex', 'gemini', 'opencode', 'amp', 'kiro', 'cursor', 'copilot', 'antigravity'];

const LAUNCH_CASES = [
  { sessionId: 'sid-1', isNew: true },
  { sessionId: 'sid-1', isNew: false },
  { sessionId: 'sid-1', isNew: true, options: null },
  { isNew: false, options: {} },
  { sessionId: 'sid-1', isNew: 1, options: {} },
  { sessionId: 'sid-1', isNew: false, options: { dangerouslySkipPermissions: true, permissionMode: 'plan', codexSandbox: 'workspace-write', codexApproval: 'never', addDirs: 'a,b' } },
  { sessionId: 'sid-1', isNew: false, options: { permissionMode: 'plan' } },
  { sessionId: 'sid-1', isNew: true, options: { permissionMode: 'acceptEdits' } },
  { sessionId: 'sid-1', isNew: true, options: { permissionMode: 'auto' } },
  { sessionId: 'sid-1', isNew: false, options: { permissionMode: 'bypassPermissions', worktree: true, chrome: true, appendSystemPrompt: 'x', model: 'opus', effort: 'high' } },
  { sessionId: 'sid-1', isNew: false, options: { codexSandbox: 'workspace-write', codexApproval: 'on-request', codexModel: 'gpt-5', codexEffort: 'xhigh', addDirs: ' C:\\a , ,C:\\b ' } },
  { sessionId: 'sid-1', isNew: false, options: { codexSandbox: 'danger-full-access', addDirs: 'x' } },
  { sessionId: 'sid-1', isNew: false, options: { codexSandbox: 'read-only', addDirs: 'x', codexApproval: 'untrusted', codexEffort: 'extreme' } },
  { sessionId: 'sid-1', isNew: false, options: { codexSandbox: 'bogus', codexModel: 123 } },
  { sessionId: 'sid-1', isNew: true, options: { forkFrom: 'parent-id', initialPrompt: 'hello there' } },
  { sessionId: 'sid-1', isNew: true, options: { initialPrompt: 'hello there', codexEffort: 'low' } },
  { sessionId: 'sid-1', isNew: false, options: { forkFrom: 'parent-id' } },
  { sessionId: 'sid-1', isNew: false, options: { geminiApproval: 'auto_edit', geminiModel: 'gemini-2.5-pro' } },
  { sessionId: 'sid-1', isNew: true, options: { geminiApproval: 'nope' } },
  { sessionId: 'sid-1', isNew: false, options: { geminiApproval: 'yolo', permissionMode: 'default' } },
  { sessionId: 'sid-1', isNew: false, options: { agyModel: 'gemini-4', effort: 'none' } },
  { sessionId: 'sid-1', isNew: true, options: { agyModel: '', effort: 'ultra', permissionMode: 'auto' } },
  { sessionId: 'sid-1', isNew: false, options: { effort: 'max', dangerouslySkipPermissions: 0 } },
  { sessionId: 'sid-1', isNew: false, options: { dangerouslySkipPermissions: 'yes' } },
];

const NEEDS_ID = [[true, {}], [false, {}], [true, { forkFrom: 'x' }], [false, { forkFrom: 'x' }]];

const TITLES = ['', '   ', '◇  Ready (my-app)', '✋  Action Required (my-app)', '✦  Working…', 'Ready to go', '⠋ Fix bug - amp - ~/app',
  'abc⠋ - amp - x', '◆ Input needed: Fix bug - amp - ~/app', 'Fix bug - amp - ~/app', '🤖 Fixing rounding', 'Fix checkout',
  'my-app ⠙ working', '[ ! ] Action Required | my-app', 'ACTION REQUIRED', 'OC | Fix api', 'kiro: hello'];

const NOTES = ['', '  ', 'Approval requested: rm -rf build', 'approval requested', 'Task complete', 'Session done', 'finished!',
  'Agent is ready', 'Waiting for approval', 'Input needed', 'needs input', 'Permission required', 'Allow this?', 'Please approve',
  'all done', 'something else', 'Needs your attention', 'action required now'];

const MATCHES = [
  [{ sessionId: 's1', originator: 'relay_abc', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z' }, { tag: 'relay_abc', spawnedAt: 0 }],
  [{ sessionId: 's1', originator: 'relay_other', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z' }, { tag: 'relay_abc', projectPath: 'C:\\proj', spawnedAt: 0 }],
  [{ sessionId: 's1', originator: 'codex_cli_rs', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z' }, { tag: 'relay_abc', projectPath: 'C:\\proj', spawnedAt: 1765739136000 }],
  [{ sessionId: 's1', originator: 'codex_cli_rs', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z' }, { tag: 'relay_abc', projectPath: 'C:\\proj', spawnedAt: 1765739142000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z' }, { projectPath: 'c:\\PROJ\\', spawnedAt: 1765739136000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z', forkedFrom: 'p' }, { forkFrom: 'p', spawnedAt: 1765739136000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', startedAt: '2026-12-14T19:05:36Z', forkedFrom: 'q' }, { forkFrom: 'p', spawnedAt: 1765739136000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', isSubagent: true, originator: 'relay_abc' }, { tag: 'relay_abc', spawnedAt: 0 }],
  [{ sessionId: null, cwd: 'C:\\proj' }, { projectPath: 'C:\\proj', spawnedAt: 0 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', created: 1765739136000, updatedAt: 1765739136000, createdAt: 1765739136000 }, { projectPath: 'C:\\proj', spawnedAt: 1765739140000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', created: 1765739136000, updatedAt: 1765739136000, createdAt: 1765739136000 }, { projectPath: 'C:\\proj', spawnedAt: 1765739142000 }],
  [{ sessionId: 's1', cwd: 'C:\\proj', createdAt: 0, updatedAt: 1765739136000 }, { projectPath: 'C:\\proj', spawnedAt: 1765739136000 }],
  [{ sessionId: 's1', cwd: 'C:\\other', created: 1765739136000, updatedAt: 1765739136000, createdAt: 1765739136000, startedAt: '2026-12-14T19:05:36Z' }, { projectPath: 'C:\\proj', spawnedAt: 0 }],
];

const ROWS = [{ sessionFile: 'C:\\x\\file.jsonl', sessionId: 'abc' }, { sessionId: 'abc' }, { sessionId: 'abc', sessionFile: '' }, {}];

const WATCH = [
  ['2026', '11', '20', 'rollout-x.jsonl'], ['2026', '11', '20', 'rollout-x.jsonl.zst'], ['2026', '11', 'x.jsonl'],
  ['my-app', 'chats', 'session-1.jsonl'], ['my-app', 'chats', 'id', 'session-sub.jsonl'], ['my-app', 'chats', 'notes.md'],
  ['opencode.db'], ['opencode-beta.db-wal'], ['other.db'], ['data.sqlite3'], ['data.sqlite3-wal'],
  ['C-work', 'agent-transcripts', 'c1', 'c1.jsonl'], ['C-work', 'agent-transcripts', 'c1', 'c1.txt'],
  ['sid', 'events.jsonl'], ['sid', 'workspace.yaml'], ['sid', 'other.txt'],
  ['abc', '.system_generated', 'logs', 'transcript_full.jsonl'], ['abc', '.system_generated', 'logs', 'transcript.jsonl'], ['abc', '.system_generated', 'steps', '4'],
  ['threads', 'T-1.log'],
];

// ---------- materializing the test data ----------

function copyTree(src, dst) {
  fs.mkdirSync(dst, { recursive: true });
  for (const d of fs.readdirSync(src, { withFileTypes: true })) {
    const s = path.join(src, d.name), t = path.join(dst, d.name);
    if (d.isDirectory()) copyTree(s, t); else fs.copyFileSync(s, t);
  }
}
function buildDbs(dir) {
  const { DatabaseSync } = require('node:sqlite');
  for (const d of fs.readdirSync(dir, { withFileTypes: true })) {
    const f = path.join(dir, d.name);
    if (d.isDirectory()) { buildDbs(f); continue; }
    if (!d.name.endsWith('.sql')) continue;
    const db = new DatabaseSync(f.slice(0, -4));
    db.exec(fs.readFileSync(f, 'utf8'));
    db.close();
    fs.rmSync(f);
  }
}
function setMtimes(dir) {
  for (const d of fs.readdirSync(dir, { withFileTypes: true })) {
    const f = path.join(dir, d.name);
    if (d.isDirectory()) setMtimes(f);
    fs.utimesSync(f, FIXED_MTIME, FIXED_MTIME);
  }
}
function materialize(scenario, root) {
  for (const d of ['home', 'appdata', 'local']) fs.mkdirSync(path.join(root, d), { recursive: true });
  if (scenario === 'full') { copyTree(path.join(DATA, 'full'), root); buildDbs(root); }
  setMtimes(root);
}
function envFor(root) {
  const env = {};
  for (const k of ['SystemRoot', 'SYSTEMROOT', 'windir', 'ComSpec', 'TEMP', 'TMP', 'NODE_OPTIONS']) if (process.env[k]) env[k] = process.env[k];
  const sys = process.env.SystemRoot || 'C:\\Windows';
  Object.assign(env, {
    PATH: path.join(sys, 'System32'),
    HOME: path.join(root, 'home'), USERPROFILE: path.join(root, 'home'), RELAY_TEST_HOME: path.join(root, 'home'),
    APPDATA: path.join(root, 'appdata'), LOCALAPPDATA: path.join(root, 'local'),
    CODEX_HOME: path.join(root, 'codex'), GEMINI_CLI_HOME: path.join(root, 'gemini'),
    XDG_DATA_HOME: path.join(root, 'xdg'), XDG_CONFIG_HOME: '', XDG_CACHE_HOME: '', OPENCODE_DB: '',
    AMP_HOME: path.join(root, 'amp'), CURSOR_CONFIG_DIR: path.join(root, 'cursor'), CURSOR_DATA_DIR: path.join(root, 'cursor'),
    COPILOT_HOME: path.join(root, 'copilot'), RELAY_AGY_HOME: path.join(root, 'agy'),
  });
  return env;
}

// ---------- the dump ----------

function clSlimFrom(src) {
  const main = fs.readFileSync(path.join(src, 'main.js'), 'utf8');
  const start = main.indexOf('function clSlim(o)');
  const end = main.indexOf('\nconst clTxChain');
  if (start < 0 || end < start) throw new Error('clSlim not found in main.js');
  return new Function(main.slice(start, end) + '\nreturn clSlim;')();
}

function run(scenario, root, src) {
  // better-sqlite3 in the original is built for Electron: stand in node:sqlite
  const shim = path.join(HERE, 'sqlite-shim.js');
  const resolve = Module._resolveFilename;
  Module._resolveFilename = function (req, ...rest) { return req === 'better-sqlite3' ? shim : resolve.call(this, req, ...rest); };
  const io = require(path.join(src, 'harnesses', 'io.js'));
  const reg = require(path.join(src, 'harnesses', 'index.js'));
  const clSlim = clSlimFrom(src);
  const plain = (v) => (v === undefined ? null : JSON.parse(JSON.stringify(v)));
  const tryv = (f) => { try { return plain(f()); } catch (e) { return { thrown: String(e && e.message || e).slice(0, 80) }; } };
  const statJ = (p) => { try { const s = io.statOf(p); return { mtimeMs: s.mtimeMs, size: s.size }; } catch { return null; } };

  const out = { scenario, harnesses: {} };
  for (const id of IDS) {
    const h = reg.getHarness(id);
    const H = {};
    H.info = {
      id: h.id, label: h.label, binary: h.binary, folderPrefix: h.folderPrefix, groupsByProject: h.groupsByProject,
      hasLaunchMatcher: typeof h.matchesLaunch === 'function',
      launchBinary: h.launchBinary ? h.launchBinary() : h.binary,
      sessionsRoot: h.sessionsRoot(),
      titleIndexPath: h.titleIndexPath ? h.titleIndexPath() : null,
    };
    H.available = h.available();
    H.folders = h.listFolders().slice().sort().map((key) => {
      const f = key.slice(h.folderPrefix.length);
      const dir = h.folderPath(f);
      const project = h.deriveProjectPath(dir, f) || null;
      return {
        key, dir, project, folderMtime: io.folderMtime(dir),
        transcripts: h.listTranscripts(dir).slice().sort().map((t) => {
          const viewer = tryv(() => h.toViewerEntries(h.readEntries ? h.readEntries(t) : io.readJsonl(t)));
          return {
            path: t, id: h.sessionIdFromPath(t), stat: statJ(t),
            row: tryv(() => h.readSessionFile(t, key, project)),
            viewer,
            records: Array.isArray(viewer) ? viewer.map(clSlim).filter(Boolean) : viewer,
            signals: h.readLaunchSignals ? tryv(() => h.readLaunchSignals(t)) : null,
          };
        }),
      };
    });
    H.titles = h.readSessionTitles ? (() => { const m = h.readSessionTitles(); return m ? Object.fromEntries([...m.entries()].sort()) : null; })() : null;
    H.models = h.readModelCatalog ? h.readModelCatalog() : [];
    H.transcriptPath = ROWS.map((r) => tryv(() => h.transcriptPath(r)));
    H.watch = WATCH.map((p) => (h.folderForWatchPath ? h.folderForWatchPath(p) : (p.length >= 4 && /\.jsonl(\.zst)?$/.test(p[p.length - 1]) ? h.folderPrefix + p.slice(0, 3).join('/') : null)));
    H.launch = LAUNCH_CASES.map((c) => tryv(() => h.buildLaunchArgs(c)));
    H.needsId = NEEDS_ID.map(([isNew, options]) => !!h.needsIdDetection({ isNew, options }));
    H.titleState = TITLES.map((t) => (h.parseTitleState ? h.parseTitleState(t) : null));
    H.notify = NOTES.map((t) => (h.classifyNotification ? h.classifyNotification(t) : null));
    H.matches = typeof h.matchesLaunch === 'function' ? MATCHES.map(([s, l]) => !!h.matchesLaunch(s, l)) : null;
    H.launchEnv = h.launchEnv ? h.launchEnv('1234-abcd_XYZ.9') : null;
    out.harnesses[id] = H;
  }
  // every file's birth time stands for "the file's own date": it differs run to run
  // (stat.birthtime is rounded like stat.mtime; new Date(birthtimeMs) truncates)
  const stats = [];
  (function walk(d) {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const f = path.join(d, e.name);
      if (e.isDirectory()) walk(f); else stats.push(fs.statSync(f));
    }
  })(root);
  // when the two agree the value says nothing about which was used: <BIRTH-ANY>
  const births = new Map();
  const both = stats.map((st) => [new Date(st.birthtimeMs).toISOString(), st.birthtime.toISOString()]);
  for (const [t, r] of both) if (t !== r) births.set(t, '<BIRTH-TRUNC>');
  for (const [t, r] of both) if (t === r) births.set(t, '<BIRTH-ANY>');
  for (const [t, r] of both) if (t !== r) births.set(r, '<BIRTH>');
  const fwd = root.replace(/\\/g, '/');
  const norm = (v) => {
    if (typeof v === 'string') { const s = v.split(root).join('<ROOT>').split(fwd).join('<ROOT>'); return births.get(s) || s; }
    if (Array.isArray(v)) return v.map(norm);
    if (v && typeof v === 'object') { const o = {}; for (const [k, x] of Object.entries(v)) o[k] = norm(x); return o; }
    return v;
  };
  return norm(plain(out));
}

function golden(src) {
  const result = { cases: { ids: IDS, launch: LAUNCH_CASES, needsId: NEEDS_ID, titles: TITLES, notes: NOTES, matches: MATCHES, rows: ROWS, watch: WATCH } };
  for (const scenario of ['empty', 'full']) {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), 'relay-parity-js-'));
    try {
      materialize(scenario, root);
      const r = spawnSync(process.execPath, ['--no-warnings', __filename, 'run', scenario, root, src], { env: envFor(root), encoding: 'utf8', maxBuffer: 64 << 20 });
      if (r.status !== 0) throw new Error(r.stderr);
      result[scenario] = JSON.parse(r.stdout);
    } finally { fs.rmSync(root, { recursive: true, force: true }); }
  }
  const f = path.join(DATA, 'expected.json');
  fs.writeFileSync(f, JSON.stringify(result, null, 1) + '\n');
  console.log('wrote', f);
}

const [mode, a, b, c] = process.argv.slice(2);
if (mode === 'golden') golden(path.resolve(a || path.join(__dirname, '../../..'), 'src'));
else if (mode === 'run') process.stdout.write(JSON.stringify(run(a, b, c)));
else { console.error('usage: node dump.js golden [session-manager dir]'); process.exit(2); }

module.exports = { LAUNCH_CASES, NEEDS_ID, TITLES, NOTES, MATCHES, ROWS, WATCH };
