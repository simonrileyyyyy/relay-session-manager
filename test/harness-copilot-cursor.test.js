const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'relay-cc-'));
process.env.COPILOT_HOME = path.join(dir, 'copilot');
process.env.CURSOR_CONFIG_DIR = path.join(dir, 'cursor');
process.env.CURSOR_DATA_DIR = path.join(dir, 'cursor');
const copilot = require('../src/harnesses/copilot');
const cursor = require('../src/harnesses/cursor');
const W = (f, s) => { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, s); };

test('copilot: session-state folders list, replay events, and launch with our id', () => {
  const sid = '1b2c3d4e-0000-4000-8000-00000000abcd';
  const d = path.join(process.env.COPILOT_HOME, 'session-state', sid);
  W(path.join(d, 'workspace.yaml'), 'id: ' + sid + '\ncwd: C:\\work\\shop\nname: "Fix checkout"\ncreated_at: 2026-12-13T09:00:00Z\n');
  const ev = [
    { id: 'e1', timestamp: '2026-12-13T09:00:00Z', type: 'session.start', data: { sessionId: sid, context: { cwd: 'C:\\work\\shop' } } },
    { id: 'e2', timestamp: '2026-12-13T09:00:05Z', type: 'user.message', data: { content: 'fix the checkout total' } },
    { id: 'e3', timestamp: '2026-12-13T09:00:09Z', type: 'assistant.message', data: { model: 'gpt-x', content: 'Reading cart.ts', reasoningText: 'check rounding', toolRequests: [{ toolCallId: 'tc1', name: 'view', arguments: { path: 'cart.ts' } }] } },
    { id: 'e4', timestamp: '2026-12-13T09:00:10Z', type: 'tool.execution_complete', data: { toolCallId: 'tc1', success: true, result: { content: 'export const total = 1' } } },
    { id: 'e5', timestamp: '2026-12-13T09:00:12Z', type: 'assistant.message', data: { content: 'Fixed the rounding.' } },
  ];
  W(path.join(d, 'events.jsonl'), ev.map((e) => JSON.stringify(e)).join('\n') + '\n');
  const files = copilot.listTranscripts();
  assert.equal(files.length, 1);
  assert.equal(copilot.sessionIdFromPath(files[0]), sid);
  assert.equal(copilot.folderForWatchPath([sid, 'events.jsonl']), 'copilot/state');
  const row = copilot.readSessionFile(files[0], 'copilot/state');
  assert.equal(row.projectPath, 'C:\\work\\shop');
  assert.equal(row.aiTitle, 'Fix checkout');
  assert.equal(row.summary, 'fix the checkout total');
  const v = copilot.toViewerEntries(copilot.readEntries(files[0]));
  assert.deepEqual(v.map((x) => x.type + ':' + x.message.content.map((c) => c.type).join('+')),
    ['user:text', 'assistant:thinking+text+tool_use', 'user:tool_result', 'assistant:text']);
  assert.equal(v[2].message.content[0].content, 'export const total = 1');
  assert.deepEqual(copilot.buildLaunchArgs({ sessionId: sid, isNew: true, options: { dangerouslySkipPermissions: true } }), ['--session-id', sid, '--allow-all']);
  assert.equal(copilot.parseTitleState('🤖 Fixing rounding'), 'busy');
  assert.equal(copilot.parseTitleState('Fix checkout'), 'idle');
  assert.ok(copilot.available());
});

test('cursor: chats with a cwd list from meta.json, transcripts replay, tools read as finished', () => {
  const cid = 'c0ffee00-1111-4222-8333-444455556666';
  W(path.join(process.env.CURSOR_CONFIG_DIR, 'chats', 'abc123', cid, 'meta.json'), JSON.stringify({ schemaVersion: 1, createdAtMs: 1765600000000, updatedAtMs: 1765600100000, hasConversation: true, title: 'Add search', cwd: 'C:\\work\\blog' }));
  W(path.join(process.env.CURSOR_CONFIG_DIR, 'chats', 'abc123', 'sub-1', 'meta.json'), JSON.stringify({ isSubagent: true, cwd: 'C:\\work\\blog' }));
  const t = path.join(process.env.CURSOR_DATA_DIR, 'projects', 'C-work-blog', 'agent-transcripts', cid, cid + '.jsonl');
  W(t, [
    { role: 'user', message: { content: [{ type: 'text', text: 'add a search box' }] } },
    { role: 'assistant', message: { content: [{ type: 'text', text: 'Looking at the header.' }, { type: 'tool_use', name: 'read_file', input: { path: 'header.tsx' } }] } },
    { type: 'turn_ended' },
    { role: 'assistant', message: { content: [{ type: 'text', text: 'Added it.' }] } },
  ].map((l) => JSON.stringify(l)).join('\n') + '\n');
  const files = cursor.listTranscripts();
  assert.deepEqual(files, [t]);
  const row = cursor.readSessionFile(t, 'cursor/projects');
  assert.equal(row.sessionId, cid);
  assert.equal(row.projectPath, 'C:\\work\\blog');
  assert.equal(row.aiTitle, 'Add search');
  const v = cursor.toViewerEntries(cursor.readEntries(t));
  assert.deepEqual(v.map((x) => x.type + ':' + x.message.content.map((c) => c.type).join('+')),
    ['user:text', 'assistant:text+tool_use', 'user:tool_result', 'assistant:text']);
  assert.equal(v[2].message.content[0].tool_use_id, v[1].message.content[1].id);
  assert.deepEqual(cursor.buildLaunchArgs({ sessionId: cid, isNew: true }), ['--new-session-id', cid]);
  assert.deepEqual(cursor.buildLaunchArgs({ sessionId: cid, isNew: false, options: { dangerouslySkipPermissions: true } }), ['--resume', cid, '--force']);
  assert.equal(cursor.folderForWatchPath(['C-work-blog', 'agent-transcripts', cid, cid + '.jsonl']), 'cursor/projects');
});

test.after(() => fs.rmSync(dir, { recursive: true, force: true }));
