// Cursor CLI (`cursor-agent`, also `agent`) harness.
//
// Chats:       <CURSOR_CONFIG_DIR or ~/.cursor>/chats/<md5(cwd)>/<chatId>/meta.json
//              {createdAtMs, updatedAtMs?, hasConversation, title?, cwd?, isSubagent?}
// Transcripts: <CURSOR_DATA_DIR or ~/.cursor>/projects/<slug>/agent-transcripts/<chatId>/<chatId>.jsonl
//              {role: user|assistant, message: {content: [text | tool_use{name, input}]}}
//   The transcript keeps no tool results, timestamps or ids; the chat's SQLite
//   store.db has more but its root blob is opaque, so it is not read.
// Launch:      `cursor-agent --new-session-id <uuid>` (our id) / `cursor-agent --resume <id>`.
// Note: Cursor is moving its CLI to "Grok Build" (late 2026); this targets the
// Cursor CLI 2026.12 release.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'cursor';
const label = 'Cursor';
const binary = 'cursor-agent';
const folderPrefix = 'cursor/';
const groupsByProject = false;

function configDir() { return process.env.CURSOR_CONFIG_DIR || (process.env.XDG_CONFIG_HOME ? path.join(process.env.XDG_CONFIG_HOME, 'cursor') : path.join(os.homedir(), '.cursor')); }
function dataDir() { return process.env.CURSOR_DATA_DIR || path.join(os.homedir(), '.cursor'); }
function sessionsRoot() { return path.join(dataDir(), 'projects'); }
function available() {
  if (process.platform === 'win32' && fs.existsSync(path.join(process.env.LOCALAPPDATA || '', 'cursor-agent'))) return true;
  return fs.existsSync(path.join(configDir(), 'chats')) || io.onPath(['cursor-agent']);
}

const ls = (d) => { try { return fs.readdirSync(d, { withFileTypes: true }); } catch { return []; } };
/** chatId → { meta, transcript } for chats that have a conversation. */
let cache = { at: 0, map: new Map() };
function chats() {
  if (Date.now() - cache.at < 1500) return cache.map;
  const map = new Map();
  for (const h of ls(path.join(configDir(), 'chats'))) if (h.isDirectory()) {
    for (const c of ls(path.join(configDir(), 'chats', h.name))) if (c.isDirectory()) {
      let meta = null; try { meta = JSON.parse(fs.readFileSync(path.join(configDir(), 'chats', h.name, c.name, 'meta.json'), 'utf8')); } catch {}
      if (meta && !meta.isSubagent) map.set(c.name, { meta, transcript: null });
    }
  }
  for (const p of ls(sessionsRoot())) if (p.isDirectory()) {
    for (const c of ls(path.join(sessionsRoot(), p.name, 'agent-transcripts'))) if (c.isDirectory() && map.has(c.name)) {
      const f = path.join(sessionsRoot(), p.name, 'agent-transcripts', c.name, c.name + '.jsonl');
      if (fs.existsSync(f)) map.get(c.name).transcript = f;
    }
  }
  cache = { at: Date.now(), map };
  return map;
}
io.registerVirtual({
  match: () => false,
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => { let m = 0; for (const c of chats().values()) if (c.transcript) { try { m = Math.max(m, fs.statSync(c.transcript).mtimeMs); } catch {} } return m; },
});

function listFolders() { return fs.existsSync(sessionsRoot()) ? [folderPrefix + 'projects'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
function listTranscripts() { return [...chats().values()].filter((c) => c.transcript && c.meta.cwd).map((c) => c.transcript); }
function sessionIdFromPath(file) { return path.basename(file, '.jsonl') || null; }
function transcriptPath({ sessionFile }) { return sessionFile || null; }
function folderForWatchPath(parts) { return parts.length === 4 && parts[1] === 'agent-transcripts' && /\.jsonl$/.test(parts[3]) ? folderPrefix + 'projects' : null; }

function readEntries(file) { return io.readJsonl(file); }
const textOf = (content) => (typeof content === 'string' ? content : (content || []).filter((b) => b && b.type === 'text').map((b) => b.text || '').join('\n'));

function readSessionFile(file, folder) {
  try {
    const sid = sessionIdFromPath(file), c = chats().get(sid);
    if (!c || !c.meta.cwd) return null;
    const stat = fs.statSync(file);
    const lines = readEntries(file).filter((l) => l.role === 'user' || l.role === 'assistant');
    const firstUser = lines.find((l) => l.role === 'user' && textOf(l.message && l.message.content).trim());
    if (!firstUser) return null;
    const first = textOf(firstUser.message.content).trim().slice(0, 120);
    const m = c.meta;
    return {
      sessionId: sid, folder, projectPath: m.cwd, runtime: id, sessionFile: file,
      summary: first, firstPrompt: first,
      created: new Date(m.createdAtMs || stat.birthtimeMs).toISOString(),
      modified: new Date(m.updatedAtMs || stat.mtimeMs).toISOString(),
      fileMtime: stat.mtime.toISOString(),
      messageCount: lines.length,
      textContent: lines.map((l) => textOf(l.message && l.message.content)).join('\n'),
      slug: null, customTitle: null, aiTitle: m.title || null,
    };
  } catch { return null; }
}

/** Cursor saves no tool output: each call gets an empty result so it reads as finished. */
function toViewerEntries(lines) {
  const out = []; let n = 0;
  for (const l of lines || []) {
    const content = l && l.message && l.message.content;
    if (l.role === 'user') {
      const text = textOf(content);
      if (text.trim()) out.push({ type: 'user', message: { role: 'user', content: [{ type: 'text', text }] } });
    } else if (l.role === 'assistant') {
      const blocks = [], results = [];
      for (const b of Array.isArray(content) ? content : [{ type: 'text', text: String(content || '') }]) {
        if (!b) continue;
        if (b.type === 'text' && b.text) blocks.push({ type: 'text', text: b.text });
        else if (b.type === 'tool_use') { const tid = b.id || 'cursor-tool-' + (++n); blocks.push({ type: 'tool_use', id: tid, name: b.name || 'tool', input: b.input || {} }); results.push({ type: 'tool_result', tool_use_id: tid, content: '' }); }
      }
      if (blocks.length) out.push({ type: 'assistant', message: { role: 'assistant', content: blocks } });
      if (results.length) out.push({ type: 'user', message: { role: 'user', content: results } });
    }
  }
  return out;
}

function needsIdDetection() { return false; }
/** The title is the chat name (or "Cursor Agent"): nothing about busy state. */
function parseTitleState() { return null; }
function classifyNotification(message) {
  const t = String(message || '');
  if (/input|approval|permission/i.test(t)) return 'attention';
  return t ? 'idle' : null;
}
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? ['--new-session-id', String(sessionId)] : ['--resume', String(sessionId)];
  if (options && options.dangerouslySkipPermissions) args.push('--force');
  else if (options && options.permissionMode === 'plan') args.push('--mode', 'plan');
  return args;
}

module.exports = {
  id, label, binary, folderPrefix, groupsByProject,
  available, sessionsRoot, listFolders, folderPath, deriveProjectPath,
  listTranscripts, sessionIdFromPath, transcriptPath, folderForWatchPath,
  readSessionFile, readEntries, toViewerEntries,
  needsIdDetection, parseTitleState, classifyNotification, buildLaunchArgs,
};
