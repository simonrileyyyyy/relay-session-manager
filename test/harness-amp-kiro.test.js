const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');
const electronBin = require('electron');
const SRC = path.join(__dirname, '..', 'src');
const amp = require('../src/harnesses/amp');

test('amp: thread messages become chat records; tool results pair by id', () => {
  const e = amp.toViewerEntries([
    { role: 'user', content: [{ type: 'text', text: 'list files' }] },
    { role: 'assistant', content: [{ type: 'thinking', thinking: 'use read' }, { type: 'tool_use', id: 't1', name: 'read', input: { path: '.' } }] },
    { role: 'user', content: [{ type: 'tool_result', toolUseID: 't1', run: { status: 'done', result: ['a.js'] } }] },
    { role: 'assistant', content: [{ type: 'text', text: 'One file.' }] },
  ]);
  assert.deepEqual(e.map((x) => x.type + ':' + x.message.content.map((c) => c.type).join('+')),
    ['user:text', 'assistant:thinking+tool_use', 'user:tool_result', 'assistant:text']);
  assert.equal(e[2].message.content[0].tool_use_id, 't1');
  assert.equal(e[2].message.content[0].content, 'a.js');
});

test('amp: title states and launch args', () => {
  assert.equal(amp.parseTitleState('⠋ Fix bug - amp - ~/app'), 'busy');
  assert.equal(amp.parseTitleState('◆ Input needed: Fix bug - amp - ~/app'), 'attention');
  assert.equal(amp.parseTitleState('Fix bug - amp - ~/app'), 'idle');
  assert.deepEqual(amp.buildLaunchArgs({ sessionId: 'T-1', isNew: false }), ['threads', 'continue', 'T-1']);
  assert.deepEqual(amp.buildLaunchArgs({ sessionId: 'x', isNew: true, options: { dangerouslySkipPermissions: true } }), ['--dangerously-allow-all']);
});

test('kiro: conversations_v2 rows list and replay as chat records', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'relay-kiro-'));
  try {
    const env = { ...process.env, ELECTRON_RUN_AS_NODE: '1', LOCALAPPDATA: dir, XDG_DATA_HOME: dir, HOME: dir, USERPROFILE: dir };
    const r = spawnSync(electronBin, ['-e', `
      const path = require('path'), fs = require('fs');
      const kiro = require(${JSON.stringify(path.join(SRC, 'harnesses', 'kiro.js'))});
      fs.mkdirSync(kiro.sessionsRoot(), { recursive: true });
      const Database = require('better-sqlite3');
      const db = new Database(path.join(kiro.sessionsRoot(), 'data.sqlite3'));
      db.exec('CREATE TABLE conversations_v2 (key TEXT, conversation_id TEXT, value TEXT, created_at INTEGER, updated_at INTEGER)');
      const state = { conversation_id: 'c1', history: [
        { user: { content: { Prompt: { prompt: 'list files' } }, timestamp: '2026-12-01T10:00:00Z' },
          assistant: { ToolUse: { message_id: 'm1', content: 'Let me look.', tool_uses: [{ id: 'tu1', name: 'fs_read', args: { path: '.' } }] } },
          request_metadata: { model_id: 'claude-x' } },
        { user: { content: { ToolUseResults: { tool_use_results: [{ tool_use_id: 'tu1', content: [{ Text: 'a.txt' }], status: 'Success' }] } } },
          assistant: { Response: { message_id: 'm2', content: 'One file: a.txt' } } } ] };
      db.prepare('INSERT INTO conversations_v2 VALUES (?,?,?,?,?)').run('C:\\\\work\\\\app', 'c1', JSON.stringify(state), 1764583200000, 1764583260000);
      db.close();
      const files = kiro.listTranscripts();
      const row = kiro.readSessionFile(files[0], 'kiro/db');
      const v = kiro.toViewerEntries(kiro.readEntries(files[0]));
      console.log(JSON.stringify({ n: files.length, id: row.sessionId, p: row.projectPath, s: row.summary,
        view: v.map((x) => x.type + ':' + x.message.content.map((c) => c.type).join('+')), res: v[2].message.content[0].content,
        launch: kiro.buildLaunchArgs({ sessionId: 'c1', isNew: false, options: { dangerouslySkipPermissions: true } }) }));
    `], { env, encoding: 'utf8' });
    assert.equal(r.status, 0, r.stderr);
    const out = JSON.parse(r.stdout.trim().split('\n').pop());
    assert.equal(out.n, 1);
    assert.equal(out.id, 'c1');
    assert.equal(out.p, 'C:\\work\\app');
    assert.equal(out.s, 'list files');
    assert.deepEqual(out.view, ['user:text', 'assistant:text+tool_use', 'user:tool_result', 'assistant:text']);
    assert.equal(out.res, 'a.txt');
    assert.deepEqual(out.launch, ['chat', '--resume-id', 'c1', '--trust-all-tools']);
  } finally { fs.rmSync(dir, { recursive: true, force: true }); }
});
