// Amp (ampcode.com) harness.
//
// Threads live on Amp's servers; the CLI is the supported way to read them:
//   amp threads list --json   → [{ id: 'T-…', title, updated, tree: 'file:///repo' | null, messageCount }]
//   amp threads export <id>   → the full thread as JSON (messages of role user|assistant
//                               with text / thinking / tool_use / tool_result blocks)
//   amp threads markdown <id> → fallback when export can't be parsed
// Sessions get virtual paths "amp::<T-id>" registered with io. The CLI writes
// per-thread logs under <cache>/logs/threads while it runs, which is what the
// file watcher sees and what marks the list as changed.
//
// Launch: `amp` (new; its thread id is detected from the list afterwards) and
// `amp threads continue <T-id>`.

const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');
const { fileURLToPath } = require('url');
const io = require('./io');

const id = 'amp';
const label = 'Amp';
const binary = 'amp';
const folderPrefix = 'amp/';
const groupsByProject = false;
const PFX = 'amp::';

function cacheDir() {
  if (process.platform === 'win32') return path.join(process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local'), 'amp');
  return path.join(process.env.XDG_CACHE_HOME || path.join(os.homedir(), '.cache'), 'amp');
}
function sessionsRoot() { return path.join(cacheDir(), 'logs'); }

/** amp's executable: its own installer's bin dir first, then PATH. */
function ampExe() {
  const home = process.env.AMP_HOME || path.join(os.homedir(), '.amp');
  for (const f of process.platform === 'win32' ? ['amp.exe', 'amp.cmd'] : ['amp']) {
    const p = path.join(home, 'bin', f); if (fs.existsSync(p)) return p;
  }
  return 'amp';
}
function available() { return fs.existsSync(sessionsRoot()) || fs.existsSync(path.join(process.env.AMP_HOME || path.join(os.homedir(), '.amp'), 'bin')) || io.onPath(['amp']); }

function runAmp(args, timeout = 20000) {
  const exe = ampExe();
  const r = spawnSync(exe, args, { encoding: 'utf8', timeout, windowsHide: true, maxBuffer: 64 * 1024 * 1024, shell: /\.cmd$/i.test(exe) || exe === 'amp' && process.platform === 'win32' });
  if (r.error || r.status !== 0) return null;
  return r.stdout;
}

let listCache = { at: 0, rows: new Map() };
function threads() {
  if (Date.now() - listCache.at < 10000) return listCache.rows;
  const out = runAmp(['threads', 'list', '--json', '--limit', '500']);
  const rows = new Map();
  let arr = null; try { arr = JSON.parse(out); } catch {}
  if (arr && !Array.isArray(arr)) arr = arr.threads || arr.items || null;
  for (const t of Array.isArray(arr) ? arr : []) {
    if (!t || !t.id) continue;
    let dir = null;
    try { if (t.tree) dir = String(t.tree).startsWith('file:') ? fileURLToPath(t.tree) : String(t.tree); } catch {}
    rows.set(t.id, { id: t.id, title: t.title || '', updated: Date.parse(t.updated) || 0, dir, count: t.messageCount || 0 });
  }
  if (out != null) listCache = { at: Date.now(), rows };
  return rows;
}
const sid = (p) => (typeof p === 'string' && p.startsWith(PFX) ? p.slice(PFX.length) : null);

io.registerVirtual({
  match: (p) => typeof p === 'string' && p.startsWith(PFX),
  stat: (p) => {
    const t = threads().get(sid(p)); if (!t) return null;
    const m = new Date(t.updated);
    return { mtime: m, mtimeMs: m.getTime(), birthtime: m, birthtimeMs: m.getTime(), size: t.count, isFile: () => true };
  },
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => {
    // newest local thread log, so a pass after amp ran re-reads the list
    let m = 0; const d = path.join(sessionsRoot(), 'threads');
    try { for (const f of fs.readdirSync(d)) { try { m = Math.max(m, fs.statSync(path.join(d, f)).mtimeMs); } catch {} } } catch {}
    try { m = Math.max(m, fs.statSync(path.join(sessionsRoot(), 'cli.log')).mtimeMs); } catch {}
    return m;
  },
});

function listFolders() { return available() ? [folderPrefix + 'threads'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
function listTranscripts() { return [...threads().values()].map((t) => PFX + t.id); }
function sessionIdFromPath(p) { return sid(p); }
function transcriptPath({ sessionFile, sessionId }) { return sessionFile || (sessionId ? PFX + sessionId : null); }
function folderForWatchPath() { return folderPrefix + 'threads'; }

// --- reading a thread ---

function findMessages(o, depth = 0) {
  if (!o || typeof o !== 'object' || depth > 4) return null;
  if (Array.isArray(o.messages)) return o.messages;
  for (const k of ['thread', 'data', 'payload']) { const m = findMessages(o[k], depth + 1); if (m) return m; }
  return null;
}
function readEntries(p) {
  const t = sid(p); if (!t) return [];
  let j = null; try { j = JSON.parse(runAmp(['threads', 'export', t], 30000)); } catch {}
  const msgs = findMessages(j);
  if (msgs) return msgs;
  const md = runAmp(['threads', 'markdown', t], 30000);
  return md ? [{ role: 'assistant', content: [{ type: 'text', text: md }], markdownFallback: true }] : [];
}
const blockText = (c) => (typeof c === 'string' ? c : Array.isArray(c) ? c.map((x) => (typeof x === 'string' ? x : x && (x.text || x.content) || '')).join('\n') : c && typeof c === 'object' ? JSON.stringify(c) : '');
function toViewerEntries(msgs) {
  const out = [];
  for (const m of msgs || []) {
    const timestamp = m.createdAt ? new Date(m.createdAt).toISOString() : undefined;
    const blocks = typeof m.content === 'string' ? [{ type: 'text', text: m.content }] : Array.isArray(m.content) ? m.content : [];
    if (m.role === 'user') {
      const text = blocks.filter((b) => b && b.type === 'text').map((b) => b.text || '').join('\n');
      const results = blocks.filter((b) => b && b.type === 'tool_result').map((b) => {
        const run = b.run || {};
        return { type: 'tool_result', tool_use_id: b.toolUseID || b.tool_use_id, content: blockText(run.result != null ? run.result : b.content), is_error: run.status === 'error' || !!b.is_error };
      });
      if (text.trim()) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text }] } });
      if (results.length) out.push({ type: 'user', timestamp, message: { role: 'user', content: results } });
    } else if (m.role === 'assistant') {
      const content = [];
      for (const b of blocks) {
        if (!b) continue;
        if (b.type === 'text' && b.text) content.push({ type: 'text', text: b.text });
        else if (b.type === 'thinking' && (b.thinking || b.text)) content.push({ type: 'thinking', thinking: b.thinking || b.text });
        else if (b.type === 'tool_use') content.push({ type: 'tool_use', id: b.id, name: b.name || 'tool', input: b.input || {} });
      }
      if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', content } });
    }
  }
  return out;
}

function readSessionFile(p, folder) {
  const t = threads().get(sid(p));
  if (!t || !t.dir) return null; // a thread with no local checkout has no project here
  const title = (t.title || '').trim() || 'Amp thread';
  const iso = new Date(t.updated || Date.now()).toISOString();
  return {
    sessionId: t.id, folder, projectPath: t.dir, runtime: id, sessionFile: p,
    summary: title.slice(0, 120), firstPrompt: title.slice(0, 120),
    created: iso, modified: iso, fileMtime: iso,
    messageCount: t.count, textContent: title,
    slug: null, customTitle: null, aiTitle: t.title || null,
  };
}

// --- launch ---

function needsIdDetection({ isNew }) { return !!isNew; }
function readLaunchSignals(p) {
  const t = threads().get(sid(p)); if (!t) return null;
  return { sessionId: t.id, cwd: t.dir, updatedAt: t.updated };
}
const same = (a, b) => !!a && !!b && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
function matchesLaunch(signals, { projectPath, spawnedAt }) {
  // the list has no creation time: a thread in this folder touched after the launch
  if (!signals || !signals.sessionId || !same(signals.cwd, projectPath)) return false;
  return signals.updatedAt >= spawnedAt - 5000;
}
// Title: "<braille spinner> <title> - amp - <cwd>" busy, "◆ Input needed: …" blocked.
function parseTitleState(title) {
  const t = String(title || '');
  if (!t) return null;
  if (/^\s*◆|input needed/i.test(t)) return 'attention';
  for (const ch of t.slice(0, 3)) { const c = ch.codePointAt(0); if (c >= 0x2800 && c <= 0x28ff) return 'busy'; }
  return /- amp -/.test(t) ? 'idle' : null;
}
function classifyNotification(message) {
  const t = String(message || '');
  if (/waiting for approval|input needed/i.test(t)) return 'attention';
  if (/agent is ready/i.test(t)) return 'idle';
  return null;
}
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? [] : ['threads', 'continue', String(sessionId)];
  if (options && options.dangerouslySkipPermissions) args.push('--dangerously-allow-all');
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
