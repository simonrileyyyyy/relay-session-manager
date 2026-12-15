// GitHub Copilot CLI (@github/copilot) harness.
//
// Layout:  <COPILOT_HOME or ~/.copilot>/session-state/<sessionId>/
//            events.jsonl   — {id, timestamp, parentId, type, data} per line
//            workspace.yaml — id, cwd, git_root, name, summary, created_at, updated_at
//   One flat folder per session (not per project): the cwd is in workspace.yaml
//   and in session.start's data.context.cwd.
// Events used: user.message{content}, assistant.message{content, reasoningText,
//   model, toolRequests[{toolCallId, name, arguments}]},
//   tool.execution_complete{toolCallId, success, result{content}, error{message}}.
//   /rewind deletes events from the file, so it is re-read whole on change.
// Launch:  `copilot --session-id <uuid>` both starts a new session with our id and
//   resumes an existing one.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'copilot';
const label = 'Copilot';
const binary = 'copilot';
const folderPrefix = 'copilot/';
const groupsByProject = false;

function home() { return process.env.COPILOT_HOME || path.join(os.homedir(), '.copilot'); }
function sessionsRoot() { return path.join(home(), 'session-state'); }
// Not a plain PATH check: VS Code puts a `copilot` shim on PATH that only says
// the CLI isn't installed.
/** A real chat folder, not just the lock files VS Code's Copilot extension also leaves there. */
function hasChats() {
  try { return fs.readdirSync(sessionsRoot()).some((n) => !n.startsWith('.')); } catch { return false; }
}
function available() {
  if (hasChats()) return true;
  if (process.platform === 'win32' && process.env.APPDATA && fs.existsSync(path.join(process.env.APPDATA, 'npm', 'copilot.cmd'))) return true;
  return process.platform !== 'win32' && io.onPath(['copilot']);
}

function sessionDirs() {
  try { return fs.readdirSync(sessionsRoot(), { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => path.join(sessionsRoot(), d.name)); } catch { return []; }
}
io.registerVirtual({
  match: () => false,
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => {
    let m = 0;
    try { m = fs.statSync(sessionsRoot()).mtimeMs; } catch {}
    for (const d of sessionDirs()) { try { m = Math.max(m, fs.statSync(path.join(d, 'events.jsonl')).mtimeMs); } catch {} }
    return m;
  },
});

function listFolders() { return fs.existsSync(sessionsRoot()) ? [folderPrefix + 'state'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
function listTranscripts() { return sessionDirs().map((d) => path.join(d, 'events.jsonl')).filter((f) => fs.existsSync(f)); }
function sessionIdFromPath(file) { return path.basename(path.dirname(file)) || null; }
function transcriptPath({ sessionFile, sessionId }) { return sessionFile || (sessionId ? path.join(sessionsRoot(), sessionId, 'events.jsonl') : null); }
function folderForWatchPath(parts) {
  return parts.length === 2 && (parts[1] === 'events.jsonl' || parts[1] === 'workspace.yaml') ? folderPrefix + 'state' : null;
}

/** The flat key: value pairs of workspace.yaml (all that is needed here). */
function workspace(file) {
  const out = {};
  try {
    for (const line of fs.readFileSync(path.join(path.dirname(file), 'workspace.yaml'), 'utf8').split(/\r?\n/)) {
      const m = /^([a-z_]+):\s*(.*)$/.exec(line); if (!m) continue;
      let v = m[2].trim();
      if (/^(['"]).*\1$/.test(v)) v = v.slice(1, -1);
      out[m[1]] = v;
    }
  } catch {}
  return out;
}

function readEntries(file) { return io.readJsonl(file); }
const str = (v) => (typeof v === 'string' ? v : v == null ? '' : Array.isArray(v) ? v.map(str).join('\n') : typeof v.text === 'string' ? v.text : JSON.stringify(v));

function readSessionFile(file, folder) {
  try {
    const stat = fs.statSync(file);
    const ev = readEntries(file);
    const ws = workspace(file);
    const start = ev.find((e) => e.type === 'session.start' || e.type === 'session.resume');
    const cwd = ws.cwd || (start && start.data && start.data.context && start.data.context.cwd) || null;
    const users = ev.filter((e) => e.type === 'user.message' && str(e.data && e.data.content).trim());
    if (!cwd || !users.length) return null;
    const first = str(users[0].data.content).trim().slice(0, 120);
    const conv = ev.filter((e) => e.type === 'user.message' || e.type === 'assistant.message');
    const times = conv.map((e) => e.timestamp).filter(Boolean).sort();
    return {
      sessionId: sessionIdFromPath(file), folder, projectPath: cwd, runtime: id, sessionFile: file,
      summary: first, firstPrompt: first,
      created: ws.created_at || times[0] || stat.birthtime.toISOString(),
      modified: times[times.length - 1] || ws.updated_at || stat.mtime.toISOString(),
      fileMtime: stat.mtime.toISOString(),
      messageCount: conv.length,
      textContent: conv.map((e) => str(e.data && e.data.content)).join('\n'),
      slug: null, customTitle: null, aiTitle: ws.name || ws.summary || null,
    };
  } catch { return null; }
}

function toViewerEntries(events) {
  const out = [];
  for (const e of events || []) {
    const d = e && e.data || {};
    const timestamp = e && e.timestamp;
    if (e.type === 'user.message') {
      const text = str(d.content);
      if (text.trim()) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text }] } });
    } else if (e.type === 'assistant.message') {
      const content = [];
      if (d.reasoningText) content.push({ type: 'thinking', thinking: str(d.reasoningText) });
      if (str(d.content)) content.push({ type: 'text', text: str(d.content) });
      for (const t of d.toolRequests || []) {
        let input = t.arguments; if (typeof input === 'string') { try { input = JSON.parse(input); } catch { input = { arguments: input }; } }
        content.push({ type: 'tool_use', id: t.toolCallId, name: t.toolTitle || t.name || 'tool', input: input || {} });
      }
      if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', model: d.model || null, content } });
    } else if (e.type === 'tool.execution_complete') {
      const r = d.result || {}, err = d.error || null;
      out.push({ type: 'user', timestamp, message: { role: 'user', content: [{
        type: 'tool_result', tool_use_id: d.toolCallId,
        content: err ? str(err.message) : str(r.content != null ? r.content : r.detailedContent), is_error: d.success === false || !!err,
      }] } });
    }
  }
  return out;
}

function needsIdDetection() { return false; }
/** While working the title is "🤖 <intent>"; otherwise the session title. */
function parseTitleState(title) {
  const t = String(title || '').trim();
  if (!t) return null;
  return t.startsWith('🤖') ? 'busy' : 'idle';
}
function classifyNotification(message) {
  const t = String(message || '');
  if (/permission|approval|attention|input/i.test(t)) return 'attention';
  return t ? 'idle' : null;
}
function buildLaunchArgs({ sessionId, options }) {
  const args = ['--session-id', String(sessionId)];
  if (options && options.dangerouslySkipPermissions) args.push('--allow-all');
  else if (options && options.permissionMode === 'plan') args.push('--plan');
  return args;
}

module.exports = {
  id, label, binary, folderPrefix, groupsByProject,
  available, sessionsRoot, listFolders, folderPath, deriveProjectPath,
  listTranscripts, sessionIdFromPath, transcriptPath, folderForWatchPath,
  readSessionFile, readEntries, toViewerEntries,
  needsIdDetection, parseTitleState, classifyNotification, buildLaunchArgs,
};
