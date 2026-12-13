// Kiro CLI (AWS, successor of Amazon Q Developer CLI) harness.
//
// Kiro is closed source. What is confirmed from the open Amazon Q CLI source it
// grew out of: conversations are ConversationState JSON in a SQLite database —
//   <data_local_dir>/kiro-cli/data.sqlite3, table conversations_v2
//     (key = cwd, conversation_id, value JSON, created_at, updated_at)
//   (older: conversations(key = cwd, value JSON), one per directory)
// data_local_dir: %LOCALAPPDATA% (Windows), ~/Library/Application Support (macOS),
// ~/.local/share (Linux). Kiro 3.x (V3) is reported to write ~/.kiro/sessions/…
// files instead; that layout is not confirmed and is not read here.
// The database is only opened read-only (it also holds auth tokens in auth_kv,
// which is never touched).
//
// Launch: `kiro-cli chat` (new; id detected afterwards) and
// `kiro-cli chat --resume-id <id>`.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'kiro';
const label = 'Kiro';
const binary = 'kiro-cli';
const folderPrefix = 'kiro/';
const groupsByProject = false;
const SEP = '::';

function dataLocal() {
  if (process.platform === 'win32') return process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
  if (process.platform === 'darwin') return path.join(os.homedir(), 'Library', 'Application Support');
  return process.env.XDG_DATA_HOME || path.join(os.homedir(), '.local', 'share');
}
function sessionsRoot() { return path.join(dataLocal(), 'kiro-cli'); }
function dbFile() { return path.join(sessionsRoot(), 'data.sqlite3'); }
function available() { return fs.existsSync(dbFile()) || io.onPath(['kiro-cli']); }

let Database = null;
function withDb(fn) {
  let db;
  try { if (!Database) Database = require('better-sqlite3'); db = new Database(dbFile(), { readonly: true, fileMustExist: true }); return fn(db); }
  catch { return null; } finally { try { db && db.close(); } catch {} }
}
const ms = (v) => { const n = Number(v); if (!Number.isFinite(n) || n <= 0) { const d = Date.parse(v); return Number.isFinite(d) ? d : 0; } return n < 1e12 ? n * 1000 : n; };

let listCache = { at: 0, rows: new Map() };
function conversations() {
  if (Date.now() - listCache.at < 1500) return listCache.rows;
  const rows = withDb((db) => {
    const has = new Set(db.prepare("SELECT name FROM sqlite_master WHERE type='table'").all().map((r) => r.name));
    const out = new Map();
    if (!has.has('conversations_v2')) return out;
    for (const r of db.prepare('SELECT key, conversation_id, created_at, updated_at FROM conversations_v2').all()) {
      if (!r.conversation_id) continue;
      out.set(r.conversation_id, { id: r.conversation_id, dir: r.key, created: ms(r.created_at), updated: ms(r.updated_at) || ms(r.created_at) });
    }
    return out;
  });
  if (rows) listCache = { at: Date.now(), rows };
  return listCache.rows;
}
const sid = (p) => { const i = String(p).lastIndexOf(SEP); return i < 0 ? null : String(p).slice(i + SEP.length); };

io.registerVirtual({
  match: (p) => typeof p === 'string' && p.startsWith(dbFile() + SEP),
  stat: (p) => {
    const c = conversations().get(sid(p)); if (!c) return null;
    const m = new Date(c.updated), b = new Date(c.created || c.updated);
    return { mtime: m, mtimeMs: m.getTime(), birthtime: b, birthtimeMs: b.getTime(), size: c.updated, isFile: () => true };
  },
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => { let m = 0; for (const x of [dbFile(), dbFile() + '-wal']) { try { m = Math.max(m, fs.statSync(x).mtimeMs); } catch {} } return m; },
});

function listFolders() { return fs.existsSync(dbFile()) ? [folderPrefix + 'db'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
function listTranscripts() { return [...conversations().values()].map((c) => dbFile() + SEP + c.id); }
function sessionIdFromPath(p) { return sid(p); }
function transcriptPath({ sessionFile }) { return sessionFile || null; }
function folderForWatchPath(parts) { return parts.length === 1 && /^data\.sqlite3(-wal)?$/.test(parts[0]) ? folderPrefix + 'db' : null; }

// --- ConversationState ---

function stateOf(p) {
  const c = sid(p); if (!c) return null;
  return withDb((db) => { const r = db.prepare('SELECT value FROM conversations_v2 WHERE conversation_id = ?').get(c); try { return r && JSON.parse(r.value); } catch { return null; } });
}
function readEntries(p) { const s = stateOf(p); return s && Array.isArray(s.history) ? s.history : []; }

const resultText = (content) => (Array.isArray(content) ? content.map((c) => {
  if (!c) return '';
  if (typeof c.Text === 'string') return c.Text;
  if (c.Json) { const j = c.Json; return [j.stdout, j.stderr].filter(Boolean).join('\n') || JSON.stringify(j); }
  return typeof c === 'string' ? c : '';
}).join('\n') : '');

/** history: [{ user: { content: { Prompt | ToolUseResults | CancelledToolUses }, timestamp }, assistant: { Response | ToolUse } }] */
function toViewerEntries(history) {
  const out = [];
  for (const turn of history || []) {
    const u = turn && turn.user, a = turn && turn.assistant;
    const timestamp = u && u.timestamp;
    const c = u && u.content || {};
    if (c.Prompt && c.Prompt.prompt) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text: c.Prompt.prompt }] } });
    const results = (c.ToolUseResults && c.ToolUseResults.tool_use_results) || [];
    if (results.length) out.push({ type: 'user', timestamp, message: { role: 'user', content: results.map((r) => ({ type: 'tool_result', tool_use_id: r.tool_use_id, content: resultText(r.content), is_error: r.status && r.status !== 'Success' })) } });
    if (a) {
      const body = a.Response || a.ToolUse || {};
      const content = [];
      if (body.content) content.push({ type: 'text', text: body.content });
      for (const t of body.tool_uses || []) content.push({ type: 'tool_use', id: t.id, name: t.orig_name || t.name || 'tool', input: t.args || t.orig_args || {} });
      const model = turn.request_metadata && turn.request_metadata.model_id || null;
      if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', model, content } });
    }
  }
  return out;
}

function readSessionFile(p, folder) {
  const c = conversations().get(sid(p)); if (!c || !c.dir) return null;
  const hist = readEntries(p);
  const prompts = hist.map((t) => t && t.user && t.user.content && t.user.content.Prompt && t.user.content.Prompt.prompt).filter(Boolean);
  if (!prompts.length) return null;
  const first = String(prompts[0]).trim().slice(0, 120);
  return {
    sessionId: c.id, folder, projectPath: c.dir, runtime: id, sessionFile: p,
    summary: first, firstPrompt: first,
    created: new Date(c.created || c.updated).toISOString(), modified: new Date(c.updated).toISOString(), fileMtime: new Date(c.updated).toISOString(),
    messageCount: hist.length * 2, textContent: prompts.join('\n'),
    slug: null, customTitle: null, aiTitle: null,
  };
}

// --- launch ---

function needsIdDetection({ isNew }) { return !!isNew; }
function readLaunchSignals(p) { const c = conversations().get(sid(p)); return c ? { sessionId: c.id, cwd: c.dir, created: c.created || c.updated } : null; }
const same = (a, b) => !!a && !!b && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
function matchesLaunch(signals, { projectPath, spawnedAt }) {
  return !!(signals && signals.sessionId && same(signals.cwd, projectPath) && signals.created >= spawnedAt - 5000);
}
/** With chat.terminalTitle on the title is "kiro: <text>"; it says nothing about busy state. */
function parseTitleState() { return null; }
function classifyNotification(message) {
  const t = String(message || '');
  if (/approval|permission|attention/i.test(t)) return 'attention';
  return t ? 'idle' : null;
}
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? ['chat'] : ['chat', '--resume-id', String(sessionId)];
  if (options && options.dangerouslySkipPermissions) args.push('--trust-all-tools');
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
