// Antigravity CLI (`agy`) harness.
//
// Home:        ~/.gemini/antigravity-cli (RELAY_AGY_HOME overrides it, for tests)
// Steps:       brain/<conversationId>/.system_generated/logs/transcript_full.jsonl
//              (transcript.jsonl is the compact copy: every tool arg is a JSON string)
//   One JSON object per step: {step_index, source, type, status, created_at,
//   content?, thinking?, error?, exit_code?, model?, tool_calls?: [{name, args}]}.
//   source USER_EXPLICIT/type USER_INPUT = the user (wrapped in <USER_REQUEST>);
//   PLANNER_RESPONSE = the model (text, thinking, tool calls without ids); the
//   tool results follow as their own steps (GENERIC, …) in call order. A step
//   can be written twice (RUNNING, then DONE): the later copy wins.
// Index:       conversation_summaries.db (SQLite) — workspace_uris, title,
//              preview, status, nesting_depth (>0 = subagent), last_modified_time.
// Launch:      `agy` starts a new conversation (its id is chosen by agy, so a
//              new session is matched to its transcript afterwards);
//              `agy --conversation <id>` resumes.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'antigravity';
const label = 'Antigravity';
const binary = 'agy';
const folderPrefix = 'antigravity/';
const groupsByProject = false;

function home() { return process.env.RELAY_AGY_HOME || path.join(os.homedir(), '.gemini', 'antigravity-cli'); }
function sessionsRoot() { return path.join(home(), 'brain'); }
/** Where agy's installer puts it (it adds that folder to PATH, which a running Relay may not have yet). */
function installedExe() {
  if (process.platform !== 'win32') return path.join(os.homedir(), '.local', 'bin', 'agy');
  const spots = [process.env.LOCALAPPDATA, path.join(os.homedir(), 'AppData', 'Local')].filter(Boolean)
    .map((d) => path.join(d, 'agy', 'bin', 'agy.exe'));
  return spots.find((f) => fs.existsSync(f)) || spots[0];
}
function available() { return fs.existsSync(home()) || fs.existsSync(installedExe()) || io.onPath(['agy']); }
/** The full path when it is safe to type unquoted (a Relay started before agy
 *  was installed has a PATH without it); otherwise the plain name. */
function launchBinary() {
  const exe = installedExe();
  // forward slashes: Git Bash drops unquoted backslashes; PowerShell and cmd accept either
  return fs.existsSync(exe) && !/\s/.test(exe) ? exe.replace(/\\/g, '/') : binary;
}

const LOGS = path.join('.system_generated', 'logs');
const ls = (d) => { try { return fs.readdirSync(d, { withFileTypes: true }); } catch { return []; } };
const size = (f) => { try { return fs.statSync(f).size; } catch { return -1; } };

/** The step log for one conversation folder: the full one, else the compact one. */
function logFor(convDir) {
  const full = path.join(convDir, LOGS, 'transcript_full.jsonl');
  const compact = path.join(convDir, LOGS, 'transcript.jsonl');
  const fs1 = size(full), fs2 = size(compact);
  if (fs1 < 0 && fs2 < 0) return null;
  return fs1 >= 0 ? full : compact;
}

// --- the summaries index (read-only; agy keeps it open in WAL mode) ---

function uriToPath(u) {
  const s = String(u || '');
  if (!/^file:/i.test(s)) return s || null;
  let p = decodeURIComponent(s.replace(/^file:\/\//i, ''));
  if (/^\/[A-Za-z]:/.test(p)) p = p.slice(1);                 // /C:/x → C:/x
  else if (!p.startsWith('/')) p = '//' + p;                   // file://server/share
  return process.platform === 'win32' ? p.replace(/\//g, '\\') : p;
}
let idx = { at: 0, map: new Map() };
function summaries() {
  if (Date.now() - idx.at < 1500) return idx.map;
  const map = new Map();
  const dbFile = path.join(home(), 'conversation_summaries.db');
  if (fs.existsSync(dbFile)) {
    let db = null;
    try {
      const Database = require('better-sqlite3');
      db = new Database(dbFile, { readonly: true, fileMustExist: true, timeout: 200 });
      for (const r of db.prepare('SELECT conversation_id, title, preview, status, workspace_uris, nesting_depth, last_modified_time FROM conversation_summaries').all()) {
        let ws = []; try { ws = JSON.parse(r.workspace_uris || '[]'); } catch {}
        map.set(r.conversation_id, {
          title: r.title || '', preview: r.preview || '', status: r.status || '',
          cwd: ws.map(uriToPath).find(Boolean) || null,
          sub: Number(r.nesting_depth) > 0,
          modified: r.last_modified_time ? Date.parse(String(r.last_modified_time).replace(' ', 'T').replace(/(\.\d{3})\d+/, '$1')) : 0,
        });
      }
    } catch { /* locked or changed: keep what we had */ if (idx.map.size) return idx.map; }
    finally { try { db && db.close(); } catch {} }
  }
  // cwd fallback: cache/last_conversations.json maps folder → its latest conversation
  const last = io.readJson(path.join(home(), 'cache', 'last_conversations.json')) || {};
  for (const [dir, cid] of Object.entries(last)) {
    const s = map.get(cid);
    if (s && !s.cwd) s.cwd = dir; else if (!s) map.set(cid, { title: '', preview: '', status: '', cwd: dir, sub: false, modified: 0 });
  }
  idx = { at: Date.now(), map };
  return map;
}

io.registerVirtual({
  match: () => false,
  matchFolder: (dir) => path.resolve(dir) === path.resolve(sessionsRoot()),
  folderMtime: () => {
    let m = 0;
    for (const d of ls(sessionsRoot())) if (d.isDirectory()) {
      const f = logFor(path.join(sessionsRoot(), d.name));
      if (f) { try { m = Math.max(m, fs.statSync(f).mtimeMs); } catch {} }
    }
    return m;
  },
});

// --- layout ---

function listFolders() { return fs.existsSync(sessionsRoot()) ? [folderPrefix + 'brain'] : []; }
function folderPath() { return sessionsRoot(); }
function deriveProjectPath() { return null; }
/** agy's own store: `agy conversations clean` deletes conversations/<id>.db but leaves brain/<id>. */
function stillSaved(cid) {
  const dir = path.join(home(), 'conversations');
  if (!fs.existsSync(dir)) return true;               // older layout: trust the logs
  return fs.existsSync(path.join(dir, cid + '.db'));
}
function listTranscripts() {
  const out = [];
  for (const d of ls(sessionsRoot())) if (d.isDirectory() && stillSaved(d.name)) {
    const f = logFor(path.join(sessionsRoot(), d.name));
    if (f) out.push(f);
  }
  return out;
}
/** …/brain/<id>/.system_generated/logs/<file> → <id> */
function sessionIdFromPath(file) {
  const parts = path.resolve(file).split(/[\\/]/);
  const i = parts.lastIndexOf('.system_generated');
  return i > 0 ? parts[i - 1] : null;
}
function transcriptPath({ sessionFile, sessionId }) {
  return sessionFile || (sessionId ? logFor(path.join(sessionsRoot(), sessionId)) : null);
}
/** <id>/.system_generated/logs/transcript(_full).jsonl → folder key */
function folderForWatchPath(parts) {
  return parts.length === 4 && parts[1] === '.system_generated' && parts[2] === 'logs' && /^transcript(_full)?\.jsonl$/.test(parts[3])
    ? folderPrefix + 'brain' : null;
}

// --- reading ---

/** Steps in order, one per step_index (the last copy written wins). */
function readEntries(file) {
  const byIdx = new Map();
  const compact = /transcript\.jsonl$/.test(file);
  for (const s of io.readJsonl(file)) {
    if (!s || typeof s !== 'object' || typeof s.step_index !== 'number') continue;
    if (compact && Array.isArray(s.tool_calls)) {
      for (const c of s.tool_calls) if (c && c.args) for (const k of Object.keys(c.args)) {
        if (typeof c.args[k] === 'string') { try { c.args[k] = JSON.parse(c.args[k]); } catch {} }
      }
    }
    byIdx.set(s.step_index, s);
  }
  return [...byIdx.values()].sort((a, b) => a.step_index - b.step_index);
}

/** The words the user typed, without agy's wrappers. */
function userText(content) {
  const s = String(content || '');
  const m = s.match(/<USER_REQUEST>\s*([\s\S]*?)\s*<\/USER_REQUEST>/);
  if (m) return m[1];
  return s.replace(/<(ADDITIONAL_METADATA|USER_SETTINGS_CHANGE)>[\s\S]*?<\/\1>/g, '').trim();
}
/** agy links files as [name](file:///C:/x/name): show the plain path, which the chat makes clickable. */
function plainLinks(text) {
  return String(text || '').replace(/\[([^\]\n]*)\]\((file:\/\/[^)\s]+)\)/g, (_m, _label, uri) => '`' + uriToPath(uri) + '`');
}
/** Tool output without the "Created At / Completed At" header. */
function resultText(content) {
  return String(content || '').replace(/^(?:(?:Created|Completed) At: [^\n]*\n)+/, '').trim();
}

function readSessionFile(file, folder) {
  try {
    const sid = sessionIdFromPath(file);
    if (!sid) return null;
    const meta = summaries().get(sid) || {};
    if (meta.sub) return null;
    const steps = readEntries(file);
    const users = steps.filter((s) => s.type === 'USER_INPUT' && userText(s.content).trim());
    if (!users.length) return null;
    let cwd = meta.cwd || null;
    if (!cwd) for (const s of steps) for (const c of s.tool_calls || []) if (!cwd && c.args && typeof c.args.Cwd === 'string') cwd = c.args.Cwd;
    if (!cwd) return null;
    const stat = fs.statSync(file);
    const first = userText(users[0].content).trim().slice(0, 120);
    const talk = steps.filter((s) => s.type === 'USER_INPUT' || (s.type === 'PLANNER_RESPONSE' && s.content));
    const times = steps.map((s) => s.created_at).filter(Boolean);
    return {
      sessionId: sid, folder, projectPath: cwd, runtime: id, sessionFile: file,
      summary: first, firstPrompt: first,
      created: times[0] || stat.birthtime.toISOString(),
      modified: new Date(Math.max(meta.modified || 0, stat.mtimeMs)).toISOString(),
      fileMtime: stat.mtime.toISOString(),
      messageCount: talk.length,
      textContent: talk.map((s) => (s.type === 'USER_INPUT' ? userText(s.content) : s.content)).join('\n'),
      slug: null, customTitle: null, aiTitle: meta.title || null,
    };
  } catch { return null; }
}

// agy tool → the chat view's names, so its cards (command, diff, file) draw the same as Claude's
function mapTool(name, a) {
  a = a || {};
  const file = a.AbsolutePath || a.Path || a.TargetFile || a.FilePath;
  switch (name) {
    case 'run_command': return { name: 'Bash', input: { command: a.CommandLine || a.Command || '', description: a.toolSummary || undefined, cwd: a.Cwd || undefined } };
    case 'read_file': case 'view_file': return { name: 'Read', input: { file_path: file } };
    case 'write_file': case 'write_to_file': return { name: 'Write', input: { file_path: file, content: a.Content != null ? a.Content : a.CodeContent } };
    case 'edit_file': case 'replace_file_content': return { name: 'Edit', input: { file_path: file, old_string: a.Target != null ? a.Target : a.TargetContent, new_string: a.Replacement != null ? a.Replacement : a.ReplacementContent } };
    case 'grep_search': return { name: 'Grep', input: { pattern: a.Query || a.Pattern, path: a.SearchPath || a.SearchDirectory } };
    case 'list_dir': return { name: 'LS', input: { path: a.DirectoryPath || file } };
    case 'search_web': return { name: 'WebSearch', input: { query: a.query || a.Query } };
    case 'read_url_content': return { name: 'WebFetch', input: { url: a.Url || a.url } };
    case 'update_steps': return { name: 'TodoWrite', input: { todos: (Array.isArray(a.steps) ? a.steps : []).map((s) => ({
      content: String((s && (s.title || s.content)) || ''),
      status: /^(done|completed?)$/i.test(s && s.status) ? 'completed' : /^(in_progress|running|active)$/i.test(s && s.status) ? 'in_progress' : 'pending',
    })) } };
    default: return { name, input: a };
  }
}

/** agy steps as Claude-style records the chat view draws. */
function toViewerEntries(steps) {
  const out = [];
  let pending = [];
  let n = 0;
  for (const s of steps || []) {
    const timestamp = s.created_at;
    if (s.type === 'USER_INPUT') {
      pending = [];
      const text = userText(s.content);
      if (text.trim()) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text }] } });
      continue;
    }
    if (s.type === 'PLANNER_RESPONSE') {
      const content = [];
      if (s.thinking) content.push({ type: 'thinking', thinking: s.thinking });
      if (s.content) content.push({ type: 'text', text: plainLinks(s.content) });
      for (const c of s.tool_calls || []) {
        const tid = 'agy-' + s.step_index + '-' + (++n);
        const t = mapTool(c.name, c.args);
        content.push({ type: 'tool_use', id: tid, name: t.name, input: t.input });
        pending.push(tid);
      }
      if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', model: s.model || null, content } });
      continue;
    }
    if (s.type === 'ERROR_MESSAGE') {
      const text = s.error || s.content;
      if (text) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', content: [{ type: 'text', text: '⚠ ' + text }] } });
      continue;
    }
    if (s.type === 'CHECKPOINT' || s.type === 'SYSTEM_MESSAGE' || s.type === 'EPHEMERAL_MESSAGE' || s.type === 'CONVERSATION_HISTORY' || s.source === 'SYSTEM' || s.source === 'SYSTEM_SDK') continue;
    // anything else from the model is the result of the oldest call still open
    if (!pending.length) continue;
    if (s.status === 'RUNNING') continue;               // still running: leave the call open
    const tid = pending.shift();
    const text = resultText(s.content);
    const exit = typeof s.exit_code === 'number' ? s.exit_code : (text.match(/^Command exited with code (-?\d+)/) || [])[1];
    out.push({ type: 'user', timestamp, message: { role: 'user', content: [{
      type: 'tool_result', tool_use_id: tid,
      content: s.status === 'ERROR' ? (s.error || text || 'Failed') : text,
      is_error: s.status === 'ERROR' || (exit != null && Number(exit) !== 0),
    }] } });
  }
  return out;
}

// --- launch & live state ---

/** agy picks the id of a new conversation, so a new launch is matched to its transcript. */
function needsIdDetection({ isNew }) { return !!isNew; }
function readLaunchSignals(file) {
  const sid = sessionIdFromPath(file); if (!sid) return null;
  const m = summaries().get(sid) || {};
  let updatedAt = m.modified || 0;
  try { updatedAt = Math.max(updatedAt, fs.statSync(file).mtimeMs); } catch {}
  let created = 0;
  try { const first = readEntries(file)[0]; created = first ? Date.parse(first.created_at) : 0; } catch {}
  return { sessionId: sid, cwd: m.cwd, createdAt: created, updatedAt };
}
const same = (a, b) => !!a && !!b && path.resolve(a).toLowerCase() === path.resolve(b).toLowerCase();
function matchesLaunch(signals, { projectPath, spawnedAt }) {
  if (!signals || !signals.sessionId || !same(signals.cwd, projectPath)) return false;
  // a conversation that began in this folder after the launch
  return (signals.createdAt || signals.updatedAt) >= spawnedAt - 5000;
}

/** agy's window title is just its program path: no busy signal there. */
function parseTitleState() { return null; }
function classifyNotification(message) {
  const t = String(message || '');
  if (/input|approval|approve|permission|allow/i.test(t)) return 'attention';
  return t ? 'idle' : null;
}

const EFFORTS = new Set(['none', 'low', 'medium', 'high', 'xhigh', 'max']);
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? [] : ['--conversation', String(sessionId)];
  if (options) {
    if (options.dangerouslySkipPermissions) args.push('--dangerously-skip-permissions');
    else if (options.permissionMode === 'plan') args.push('--mode', 'plan');
    else if (options.permissionMode === 'acceptEdits') args.push('--mode', 'accept-edits');
    else if (options.permissionMode === 'auto') args.push('--mode', 'auto');
    if (options.agyModel) args.push('--model', String(options.agyModel));
    if (EFFORTS.has(options.effort)) args.push('--effort', options.effort);
  }
  return args;
}

module.exports = {
  id, label, binary, folderPrefix, groupsByProject,
  available, launchBinary, sessionsRoot, listFolders, folderPath, deriveProjectPath,
  listTranscripts, sessionIdFromPath, transcriptPath, folderForWatchPath,
  readSessionFile, readEntries, toViewerEntries,
  needsIdDetection, readLaunchSignals, matchesLaunch,
  parseTitleState, classifyNotification, buildLaunchArgs,
  // exported for tests
  userText, resultText, uriToPath, mapTool, plainLinks,
};
