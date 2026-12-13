// Gemini CLI (@google/gemini-cli) harness.
//
// Layout:  <GEMINI_CLI_HOME or ~>/.gemini/tmp/<slug>/chats/session-<date>-<id8>.jsonl
//   <slug>/.project_root holds the absolute project path, so a slug folder is
//   one project (groupsByProject). Subagent transcripts sit one level deeper,
//   in chats/<parentId>/, and are not listed.
// Format:  append-only JSONL event log. Line 1 is metadata {sessionId, ...};
//   then MessageRecords ({id, type: user|gemini|info|error|warning, content,
//   toolCalls[], thoughts[], model}) — the same id may repeat with newer content,
//   keep the latest at its first position — and ops: {$set}, {$rewindTo: id},
//   {$patch: {updates, removeIds, orderIds}}. Legacy single-object .json files
//   hold {sessionId, messages: [...]}.
// Launch:  `gemini --session-id <uuid>` for a new chat (the id is ours), and
//   `gemini --resume <uuid>` to continue.

const fs = require('fs');
const os = require('os');
const path = require('path');
const io = require('./io');

const id = 'gemini';
const label = 'Gemini';
const binary = 'gemini';
const folderPrefix = 'gemini/';
const groupsByProject = true;

const FILE_RE = /^session-.*\.jsonl?$/i;

function geminiHome() {
  return path.join(process.env.GEMINI_CLI_HOME || os.homedir(), '.gemini');
}
function sessionsRoot() { return path.join(geminiHome(), 'tmp'); }
function available() { return fs.existsSync(sessionsRoot()) || io.onPath(['gemini']); }

function listFolders() {
  const out = [];
  try {
    for (const d of fs.readdirSync(sessionsRoot(), { withFileTypes: true })) {
      if (d.isDirectory() && fs.existsSync(path.join(sessionsRoot(), d.name, 'chats'))) out.push(folderPrefix + d.name);
    }
  } catch {}
  return out;
}
function folderPath(folder) { return path.join(sessionsRoot(), String(folder), 'chats'); }
function deriveProjectPath(dir) {
  try { return fs.readFileSync(path.join(dir, '..', '.project_root'), 'utf8').trim() || null; } catch { return null; }
}
function listTranscripts(dir) {
  try { return fs.readdirSync(dir).filter((f) => FILE_RE.test(f)).map((f) => path.join(dir, f)); } catch { return []; }
}
/** The full id is on line 1; the file name only carries its first 8 characters. */
function sessionIdFromPath(file) {
  try {
    const head = io.readHead(file, 16384);
    const first = JSON.parse(head.slice(0, head.indexOf('\n') > 0 ? head.indexOf('\n') : head.length));
    return first && typeof first.sessionId === 'string' ? first.sessionId : null;
  } catch { return null; }
}
function transcriptPath({ sessionFile }) { return sessionFile || null; }
/** <slug>/chats/<file> → folder key (subagent files one level deeper are ignored). */
function folderForWatchPath(parts) {
  return parts.length === 3 && parts[1] === 'chats' && FILE_RE.test(parts[2]) ? folderPrefix + parts[0] : null;
}

// --- reading ---

function textOf(content) {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return content && typeof content.text === 'string' ? content.text : '';
  return content.map((p) => (typeof p === 'string' ? p : p && typeof p.text === 'string' ? p.text : '')).join('');
}

/** Replay the event log into the conversation as it stands now. */
function replay(file) {
  if (/\.json$/i.test(file)) {
    const j = io.readJson(file) || {};
    return { meta: j, messages: Array.isArray(j.messages) ? j.messages : [] };
  }
  const meta = {};
  const order = [];
  const byId = new Map();
  for (const line of io.readText(file).split('\n')) {
    if (!line.trim()) continue;
    let o; try { o = JSON.parse(line); } catch { continue; }
    if (!o || typeof o !== 'object') continue;
    if (o.$set) { Object.assign(meta, o.$set); continue; }
    if (o.$rewindTo) {
      const i = order.indexOf(o.$rewindTo);
      if (i >= 0) for (const gone of order.splice(i)) byId.delete(gone);
      continue;
    }
    if (o.$patch) {
      const p = o.$patch;
      for (const u of p.updates || []) {
        const m = u && byId.get(u.id); if (!m) continue;
        const { toolCalls, ...rest } = u;
        Object.assign(m, rest);
        if (Array.isArray(toolCalls)) for (const tc of toolCalls) {
          const t = (m.toolCalls || []).find((x) => x.id === tc.id);
          if (t) Object.assign(t, tc); else (m.toolCalls = m.toolCalls || []).push(tc);
        }
      }
      for (const rid of p.removeIds || []) { byId.delete(rid); const i = order.indexOf(rid); if (i >= 0) order.splice(i, 1); }
      if (Array.isArray(p.orderIds)) { const keep = p.orderIds.filter((x) => byId.has(x)); order.splice(0, order.length, ...keep, ...order.filter((x) => !keep.includes(x))); }
      continue;
    }
    if (o.id && o.type) {
      if (!byId.has(o.id)) order.push(o.id);
      byId.set(o.id, o);
      continue;
    }
    if (o.sessionId && !meta.sessionId) Object.assign(meta, o); // line 1
  }
  return { meta, messages: order.map((x) => byId.get(x)).filter(Boolean) };
}

function readEntries(file) { return replay(file).messages; }

function readSessionFile(filePath, folder, projectPath) {
  try {
    const stat = fs.statSync(filePath);
    const { meta, messages } = replay(filePath);
    const sessionId = meta.sessionId || sessionIdFromPath(filePath);
    if (!sessionId || !projectPath) return null;
    const conv = messages.filter((m) => m.type === 'user' || m.type === 'gemini');
    const firstUser = conv.find((m) => m.type === 'user' && textOf(m.displayContent || m.content).trim());
    if (!firstUser) return null;
    const first = textOf(firstUser.displayContent || firstUser.content).trim().slice(0, 120);
    const times = conv.map((m) => m.timestamp).filter(Boolean).sort();
    return {
      sessionId, folder, projectPath, runtime: id, sessionFile: filePath,
      summary: first, firstPrompt: first,
      created: meta.startTime || times[0] || stat.birthtime.toISOString(),
      modified: times[times.length - 1] || meta.lastUpdated || stat.mtime.toISOString(),
      fileMtime: stat.mtime.toISOString(),
      messageCount: conv.length,
      textContent: conv.map((m) => textOf(m.content)).join('\n'),
      slug: null, customTitle: null, aiTitle: meta.summary || null,
    };
  } catch { return null; }
}

function resultText(result) {
  if (result == null) return '';
  if (typeof result === 'string') return result;
  if (!Array.isArray(result)) result = [result];
  return result.map((r) => {
    if (!r) return '';
    if (typeof r.text === 'string') return r.text;
    const fr = r.functionResponse;
    if (fr) { const resp = fr.response || {}; return typeof resp.output === 'string' ? resp.output : typeof resp.error === 'string' ? resp.error : JSON.stringify(resp); }
    return '';
  }).join('\n');
}

/** Gemini messages as Claude-style records the chat view draws. */
function toViewerEntries(messages) {
  const out = [];
  for (const m of messages || []) {
    const timestamp = m.timestamp;
    if (m.type === 'user') {
      const text = textOf(m.displayContent || m.content);
      if (text.trim()) out.push({ type: 'user', timestamp, message: { role: 'user', content: [{ type: 'text', text }] } });
      continue;
    }
    if (m.type === 'error') {
      const text = textOf(m.content);
      if (text) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', content: [{ type: 'text', text: '⚠ ' + text }] } });
      continue;
    }
    if (m.type !== 'gemini') continue;
    const content = [];
    const thought = (m.thoughts || []).map((t) => [t.subject, t.description].filter(Boolean).join(': ')).filter(Boolean).join('\n');
    if (thought) content.push({ type: 'thinking', thinking: thought });
    const text = textOf(m.content);
    if (text) content.push({ type: 'text', text });
    const calls = m.toolCalls || [];
    for (const tc of calls) content.push({ type: 'tool_use', id: tc.id, name: tc.displayName || tc.name || 'tool', input: tc.args || {} });
    if (content.length) out.push({ type: 'assistant', timestamp, message: { role: 'assistant', model: m.model || null, content } });
    const results = calls.filter((tc) => tc.result != null || tc.status === 'error' || tc.status === 'cancelled');
    if (results.length) out.push({ type: 'user', timestamp, message: { role: 'user', content: results.map((tc) => ({
      type: 'tool_result', tool_use_id: tc.id,
      content: resultText(tc.result) || (typeof tc.resultDisplay === 'string' ? tc.resultDisplay : '') || tc.status,
      is_error: tc.status === 'error',
    })) } });
  }
  return out;
}

// --- launch & live state ---

function needsIdDetection() { return false; }

/** Title (OSC 0): "◇  Ready (dir)", "✋  Action Required (dir)", "✦  Working…". */
function parseTitleState(title) {
  const t = String(title || '').trim();
  if (!t) return null;
  if (t.startsWith('✋') || /action required/i.test(t)) return 'attention';
  if (t.startsWith('◇') || /^ready\b/i.test(t)) return 'idle';
  if (t.startsWith('✦')) return 'busy';
  return null;
}
function classifyNotification(message) {
  const t = String(message || '');
  if (/attention|approval|permission|action required/i.test(t)) return 'attention';
  if (/complete|finished|done/i.test(t)) return 'idle';
  return null;
}

const APPROVAL = new Set(['default', 'auto_edit', 'yolo', 'plan']);
function buildLaunchArgs({ sessionId, isNew, options }) {
  const args = isNew ? ['--session-id', String(sessionId)] : ['--resume', String(sessionId)];
  if (options) {
    if (options.dangerouslySkipPermissions) args.push('--approval-mode', 'yolo');
    else if (options.permissionMode === 'plan') args.push('--approval-mode', 'plan');
    else if (options.permissionMode === 'acceptEdits') args.push('--approval-mode', 'auto_edit');
    else if (APPROVAL.has(options.geminiApproval)) args.push('--approval-mode', options.geminiApproval);
    if (options.geminiModel) args.push('--model', String(options.geminiModel));
  }
  return args;
}

module.exports = {
  id, label, binary, folderPrefix, groupsByProject,
  available, sessionsRoot, listFolders, folderPath, deriveProjectPath,
  listTranscripts, sessionIdFromPath, transcriptPath, folderForWatchPath,
  readSessionFile, readEntries, toViewerEntries,
  needsIdDetection, parseTitleState, classifyNotification, buildLaunchArgs,
  // exported for tests
  replay,
};
