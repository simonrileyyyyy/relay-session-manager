const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'relay-gemini-'));
process.env.GEMINI_CLI_HOME = dir;
const gemini = require('../src/harnesses/gemini');

const SID = '9b1c0d2e-1111-4222-8333-444455556666';
const slug = path.join(dir, '.gemini', 'tmp', 'my-app');
const chats = path.join(slug, 'chats');
fs.mkdirSync(chats, { recursive: true });
fs.writeFileSync(path.join(slug, '.project_root'), 'C:\\work\\my-app');
const file = path.join(chats, 'session-2026-12-13T10-00-9b1c0d2e.jsonl');
const lines = [
  { sessionId: SID, projectHash: 'e3b0', startTime: '2026-12-13T10:00:00.000Z', lastUpdated: '2026-12-13T10:00:00.000Z' },
  { id: 'm1', timestamp: '2026-12-13T10:01:00.000Z', type: 'user', content: [{ text: 'Fix the login bug' }] },
  { id: 'm2', timestamp: '2026-12-13T10:02:00.000Z', type: 'gemini', content: 'Looking…', model: 'gemini-2.5-pro' },
  // same id again with the finished content and a tool call
  { id: 'm2', timestamp: '2026-12-13T10:02:00.000Z', type: 'gemini', content: 'Patched auth.ts.', model: 'gemini-2.5-pro',
    thoughts: [{ subject: 'Plan', description: 'read auth.ts' }],
    toolCalls: [{ id: 'tc-1', name: 'read_file', displayName: 'ReadFile', args: { file_path: 'auth.ts' }, status: 'success',
      result: [{ functionResponse: { id: 'tc-1', name: 'read_file', response: { output: 'export const x = 1' } } }] }] },
  { id: 'm3', timestamp: '2026-12-13T10:03:00.000Z', type: 'user', content: 'Also add tests' },
  { id: 'm4', timestamp: '2026-12-13T10:04:00.000Z', type: 'gemini', content: 'Added tests.' },
  { $rewindTo: 'm3' },
  { $set: { lastUpdated: '2026-12-13T10:05:00.000Z', summary: 'Fix login bug' } },
  { $patch: { updates: [{ id: 'm2', toolCalls: [{ id: 'tc-1', result: [{ text: 'masked-output' }] }] }] } },
  { id: 'm5', timestamp: '2026-12-13T10:06:00.000Z', type: 'info', content: 'switched model' },
];
fs.writeFileSync(file, lines.map((l) => JSON.stringify(l)).join('\n') + '\n');

test('folders, project path and ids come from the slug folder and line 1', () => {
  assert.deepEqual(gemini.listFolders(), ['gemini/my-app']);
  const fp = gemini.folderPath('my-app');
  assert.equal(gemini.deriveProjectPath(fp), 'C:\\work\\my-app');
  assert.deepEqual(gemini.listTranscripts(fp), [file]);
  assert.equal(gemini.sessionIdFromPath(file), SID);
  assert.equal(gemini.folderForWatchPath(['my-app', 'chats', path.basename(file)]), 'gemini/my-app');
  assert.equal(gemini.folderForWatchPath(['my-app', 'chats', SID, 'sub.jsonl']), null);
});

test('the event log replays: latest copy of an id, rewinds drop later messages, patches apply', () => {
  const msgs = gemini.readEntries(file);
  assert.deepEqual(msgs.map((m) => m.id), ['m1', 'm2', 'm5']);
  assert.equal(msgs[1].content, 'Patched auth.ts.');
  assert.deepEqual(msgs[1].toolCalls[0].result, [{ text: 'masked-output' }]);
});

test('session row uses the AI title and counts only conversation', () => {
  const row = gemini.readSessionFile(file, 'gemini/my-app', 'C:\\work\\my-app');
  assert.equal(row.sessionId, SID);
  assert.equal(row.runtime, 'gemini');
  assert.equal(row.aiTitle, 'Fix login bug');
  assert.equal(row.summary, 'Fix the login bug');
  assert.equal(row.messageCount, 2);
  assert.equal(row.sessionFile, file);
});

test('viewer entries: text, thinking, tool call and its result', () => {
  const e = gemini.toViewerEntries(gemini.readEntries(file));
  assert.equal(e[0].type, 'user');
  assert.deepEqual(e[1].message.content.map((c) => c.type), ['thinking', 'text', 'tool_use']);
  assert.equal(e[1].message.content[2].name, 'ReadFile');
  assert.equal(e[2].message.content[0].type, 'tool_result');
  assert.equal(e[2].message.content[0].tool_use_id, 'tc-1');
  assert.equal(e[2].message.content[0].content, 'masked-output');
});

test('launch: our id for new chats, --resume to continue, permissions map to approval modes', () => {
  assert.deepEqual(gemini.buildLaunchArgs({ sessionId: 'a', isNew: true }), ['--session-id', 'a']);
  assert.deepEqual(gemini.buildLaunchArgs({ sessionId: 'a', isNew: false, options: { dangerouslySkipPermissions: true } }), ['--resume', 'a', '--approval-mode', 'yolo']);
  assert.deepEqual(gemini.buildLaunchArgs({ sessionId: 'a', isNew: false, options: { permissionMode: 'plan' } }), ['--resume', 'a', '--approval-mode', 'plan']);
});

test('title states', () => {
  assert.equal(gemini.parseTitleState('◇  Ready (my-app)'), 'idle');
  assert.equal(gemini.parseTitleState('✋  Action Required (my-app)'), 'attention');
  assert.equal(gemini.parseTitleState('✦  Working…'), 'busy');
});

test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
