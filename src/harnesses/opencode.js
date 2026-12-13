// OpenCode (sst/opencode) harness.
//
// Sessions live in SQLite, not files: <XDG_DATA_HOME or ~/.local/share>/opencode/
// opencode.db (OPENCODE_DB overrides; other channels write opencode-<channel>.db).
// Two schemas share the file — 1.x (`opencode-ai`): session / message / part,
// 2.x (`@opencode/cli`): session_v2 / session_message / session_part, copied from
// the 1.x tables on upgrade. Both are read; 2.x wins for an id in both.
//
// Each session gets a virtual transcript path "<db>::<sessionId>", registered with
// io so the indexer's mtime checks read session.time_updated instead of a file.
// The database is only ever opened read-only.
//
// Launch: `opencode` (new; the session is created by the first prompt, so its id
// is detected afterwards: newest top-level session in this directory), and
// `opencode -s <id>` to continue.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'opencode';
const label = 'OpenCode';
const binary = 'opencode';
const folderPrefix = 'opencode/';
const groupsByProject = false;
const SEP = '::';

function dataDir() {
  return path.join(process.env.XDG_DATA_HOME || path.join(os.homedir(), '.local', 'share'), 'opencode');
}
function dbFiles() {
  if (process.env.OPENCODE_DB) return fs.existsSync(process.env.OPENCODE_DB) ? [process.env.OPENCODE_DB] : [];
  try { return fs.readdirSync(dataDir()).filter((f) => /^opencode(-[\w.-]+)?\.db$/.test(f)).map((f) => path.join(dataDir(), f)); } catch { return []; }
}
function sessionsRoot() { return process.env.OPENCODE_DB ? path.dirname(process.env.OPENCODE_DB) : dataDir(); }
function available() { return dbFiles().length > 0 || io.onPath(['opencode']); }

let Database = null;
function open(file) {
  if (!Database) Database = require('better-sqlite3');
  return new Database(file, { readonly: true, fileMustExist: true });
}
function withDb(file, fn) {
  let db; try { db = open(file); return fn(db); } catch { return null; } finally { try { db && db.close(); } catch {} }
}
const tablesOf = (db) => new Set(db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name));
const pj = (v) => { if (v == null) return null; if (typeof v === 'object') return v; try { return JSON.parse(v); } catch { return null; } };
const winPath = (p) => (p && process.platform === 'win32' ? String(p).replace(/\//g, '\\') : p);

// --- session list, cached briefly (the indexer stats every session in a pass) ---
const listCache = new Map();
function sessionsIn(file) {
  const c = listCache.get(file);
  if (c && Date.now() - c.at < 1500) return c.rows;
  const rows = withDb(file, (db) => {
    const t = tablesOf(db), out = new Map();
    const take = (table, v) => {
      if (!t.has(table)) return;
      for (const r of db.prepare('SELECT * FROM ' + table).all()) {
        if (r.parent_id) continue; // subagent / child sessions
        out.set(r.id, { id: r.id, v, directory: winPath(r.directory), title: r.title || '', created: r.time_created, updated: r.time_updated || r.time_created, archived: r.time_archived || null, revert: pj(r.revert) });
      }
    };
    take('session', 1);
    take('session_v2', 2);
    return out;
  }) || new Map();
  listCache.set(file, { at: Date.now(), rows });
  return rows;
}
const split = (p) => { const i = String(p).lastIndexOf(SEP); return i < 0 ? null : { file: p.slice(0, i), sid: p.slice(i + SEP.length) }; };
function sessionOf(p) { const s = split(p); return s ? sessionsIn(s.file).get(s.sid) || null : null; }

io.registerVirtual({
  match: (p) => typeof p === 'string' && p.includes(SEP) && /opencode[^\\/]*\.db::/.test(p),
  stat: (p) => {
    const s = sessionOf(p); if (!s) return null;
    const m = new Date(Number(s.updated) || 0), b = new Date(Number(s.created) || 0);
    return { mtime: m, mtimeMs: m.getTime(), birthtime: b, birthtimeMs: b.getTime(), size: Number(s.updated) || 0, isFile: () => true };
  },
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => {
    let m = 0;
    for (const f of dbFiles()) for (const x of [f, f + '-wal']) { try { m = Math.max(m, fs.statSync(x).mtimeMs); } catch {} }
    return m;
  },
});

// One folder for everything: like codex, a session carries its own project path.
function listFolders() { return dbFiles().length ? [folderPrefix + 'db'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
function listTranscripts() {
  const out = [];
  for (const f of dbFiles()) for (const s of sessionsIn(f).values()) if (!s.archived) out.push(f + SEP + s.id);
  return out;
}
function sessionIdFromPath(p) { const s = split(p); return s ? s.sid : null; }
function transcriptPath({ sessionFile }) { return sessionFile || null; }
function folderForWatchPath(parts) {
  return parts.length === 1 && /^opencode(-[\w.-]+)?\.db(-wal)?$/.test(parts[0]) ? folderPrefix + 'db' : null;
}

// --- messages ---

/** Normalised messages: [{ role: 'user'|'assistant', time, text, parts: [...] }] */
function readEntries(p) {
  const s = split(p); if (!s) return [];
  const meta = sessionOf(p);
  return withDb(s.file, (db) => {
    const t = tablesOf(db);
    let msgs = [];
    if (meta && meta.v === 2 && t.has('session_message')) {
      const parts = new Map();
      for (const r of db.prepare('SELECT message_id, ordinal, type, data FROM session_part WHERE session_id = ? ORDER BY message_id, ordinal').all(s.sid)) {
        if (!parts.has(r.message_id)) parts.set(r.message_id, []);
        parts.get(r.message_id).push(pj(r.data) || {});
      }
      for (const r of db.prepare('SELECT id, type, time_created, data FROM session_message WHERE session_id = ? ORDER BY seq').all(s.sid)) {
        const d = pj(r.data) || {};
        if (r.type === 'user') msgs.push({ id: r.id, role: 'user', time: r.time_created, text: d.text || '' });
        else if (r.type === 'assistant') {
          const ps = (parts.get(r.id) || []).slice();
          if (Array.isArray(d.content)) ps.push(...d.content); else if (typeof d.content === 'string') ps.push({ type: 'text', text: d.content });
          msgs.push({ id: r.id, role: 'assistant', time: r.time_created, model: d.model && d.model.id, parts: ps.map(v2Part) });
        }
      }
    } else if (t.has('message')) {
      const parts = new Map();
      for (const r of db.prepare('SELECT id, message_id, data FROM part WHERE session_id = ? ORDER BY id').all(s.sid)) {
        if (!parts.has(r.message_id)) parts.set(r.message_id, []);
        parts.get(r.message_id).push(pj(r.data) || {});
      }
      for (const r of db.prepare('SELECT id, time_created, data FROM message WHERE session_id = ? ORDER BY time_created, id').all(s.sid)) {
        const d = pj(r.data) || {};
        const ps = (parts.get(r.id) || []).map(v1Part);
        if (d.role === 'user') msgs.push({ id: r.id, role: 'user', time: r.time_created, text: ps.filter((x) => x.kind === 'text').map((x) => x.text).join('\n') });
        else if (d.role === 'assistant') msgs.push({ id: r.id, role: 'assistant', time: r.time_created, model: d.modelID || null, parts: ps });
      }
    }
    // an undo that hasn't been committed: messages from revert.messageID on are gone
    const cut = meta && meta.revert && meta.revert.messageID;
    if (cut) { const i = msgs.findIndex((m) => m.id === cut); if (i >= 0) msgs = msgs.slice(0, i); }
    return msgs;
  }) || [];
}
function contentText(c) {
  if (typeof c === 'string') return c;
  if (!Array.isArray(c)) return '';
  return c.map((x) => (x && x.type === 'text' ? x.text : x && x.type === 'file' ? '[file ' + (x.uri || '') + ']' : '')).join('\n');
}
function v2Part(p) {
  if (p.type === 'text') return { kind: 'text', text: p.text || '' };
  if (p.type === 'reasoning') return { kind: 'thinking', text: p.text || '' };
  if (p.type === 'tool') {
    const st = p.state || {};
    return { kind: 'tool', id: p.id, name: p.name || 'tool', input: pj(st.input) || st.input || {}, status: st.status, output: st.status === 'error' ? String(st.error || 'error') : contentText(st.content) };
  }
  return { kind: 'other' };
}
function v1Part(p) {
  if (p.type === 'text') return { kind: 'text', text: p.text || '' };
  if (p.type === 'reasoning') return { kind: 'thinking', text: p.text || '' };
  if (p.type === 'tool') {
    const st = p.state || {};
    return { kind: 'tool', id: p.callID || p.id, name: p.tool || 'tool', input: st.input || {}, status: st.status, output: st.status === 'error' ? String(st.error || 'error') : typeof st.output === 'string' ? st.output : contentText(st.output) };
  }
  return { kind: 'other' };
}

function toViewerEntries(msgs) {
  const out = [];
  for (const m of msgs || []) {
    const timestamp = m.time ? new Date(Number(m.time)).toISOString() : undefined;
    if (m.role === 'user') {
      if (m.text && m.text.trim()) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text: m.text }] } });
      continue;
    }
    const content = [], results = [];
    for (const p of m.parts || []) {
      if (p.kind === 'text' && p.text) content.push({ type: 'text', text: p.text });
      else if (p.kind === 'thinking' && p.text) content.push({ type: 'thinking', thinking: p.text });
      else if (p.kind === 'tool') {
        content.push({ type: 'tool_use', id: p.id, name: p.name, input: p.input || {} });
        if (p.status === 'completed' || p.status === 'error') results.push({ type: 'tool_result', tool_use_id: p.id, content: p.output || '', is_error: p.status === 'error' });
      }
    }
    if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', model: m.model || null, content } });
    if (results.length) out.push({ type: 'user', timestamp, message: { role: 'user', content: results } });
  }
  return out;
}

function readSessionFile(p, folder) {
  const s = sessionOf(p); if (!s || !s.directory) return null;
  const msgs = readEntries(p);
  const users = msgs.filter((m) => m.role === 'user' && m.text && m.text.trim());
  if (!users.length) return null;
  const first = users[0].text.trim().slice(0, 120);
  const iso = (n) => new Date(Number(n) || Date.now()).toISOString();
  return {
    sessionId: s.id, folder, projectPath: s.directory, runtime: id, sessionFile: p,
    summary: first, firstPrompt: first,
    created: iso(s.created), modified: iso(s.updated), fileMtime: iso(s.updated),
    messageCount: msgs.length,
    textContent: msgs.map((m) => m.role === 'user' ? m.text : (m.parts || []).filter((x) => x.kind === 'text').map((x) => x.text).join('\n')).join('\n'),
    slug: null, customTitle: null, aiTitle: s.title && !/^new session/i.test(s.title) ? s.title : null,
  };
}

// --- launch ---

function needsIdDetection({ isNew }) { return !!isNew; }
function readLaunchSignals(p) {
  const s = sessionOf(p); if (!s) return null;
  return { sessionId: s.id, cwd: s.directory, startedAt: new Date(Number(s.created) || 0).toISOString() };
}
const same = (a, b) => !!a && !!b && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
function matchesLaunch(signals, { projectPath, spawnedAt }) {
  if (!signals || !signals.sessionId || !same(signals.cwd, projectPath)) return false;
  const started = Date.parse(signals.startedAt);
  return Number.isFinite(started) && started >= spawnedAt - 5000;
}
/** Title is "OpenCode" or "OC | <session title>": nothing about busy/idle. */
function parseTitleState() { return null; }
function classifyNotification(message) {
  const t = String(message || '');
  if (/permission|needs input|needs response|attention/i.test(t)) return 'attention';
  if (/session done|done|finished/i.test(t)) return 'idle';
  return null;
}
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? [] : ['-s', String(sessionId)];
  if (options && options.dangerouslySkipPermissions) args.push('--auto');
  return args;
}

module.exports = {
  id, label, binary, folderPrefix, groupsByProject,
  available, sessionsRoot, listFolders, folderPath, deriveProjectPath,
  listTranscripts, sessionIdFromPath, transcriptPath, folderForWatchPath,
  readSessionFile, readEntries, toViewerEntries,
  needsIdDetection, readLaunchSignals, matchesLaunch,
  parseTitleState, classifyNotification, buildLaunchArgs,
};
