const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');

const electronBin = require('electron');
const SRC = path.join(__dirname, '..', 'src');

// better-sqlite3 is built for Electron, so the scenario runs there.
function run(code, dir) {
  const r = spawnSync(electronBin, ['-e', code], {
    cwd: path.join(__dirname, '..'),
    env: { ...process.env, ELECTRON_RUN_AS_NODE: '1', XDG_DATA_HOME: dir, OPENCODE_DB: '' },
    encoding: 'utf8',
  });
  assert.equal(r.status, 0, r.stderr);
  return JSON.parse(r.stdout.trim().split('\n').pop());
}

test('reads 1.x and 2.x sessions, hides child and archived ones, honours an undo', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'relay-opencode-'));
  try {
    const out = run(`
      const path = require('path'), fs = require('fs');
      const Database = require('better-sqlite3');
      const dataDir = path.join(process.env.XDG_DATA_HOME, 'opencode'); fs.mkdirSync(dataDir, { recursive: true });
      const db = new Database(path.join(dataDir, 'opencode.db'));
      db.exec(\`
        CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, revert TEXT);
        CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
        CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, data TEXT);
        CREATE TABLE session_v2 (id TEXT PRIMARY KEY, project_id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, revert TEXT);
        CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);
        CREATE TABLE session_part (message_id TEXT, ordinal INTEGER, session_id TEXT, type TEXT, data TEXT);
      \`);
      const J = JSON.stringify;
      // 1.x session with a tool call
      db.prepare('INSERT INTO session VALUES (?,?,?,?,?,?,?,?,?)').run('ses_old', 'p', null, 'C:/work/api', 'Fix api', 1765600000000, 1765600005000, null, null);
      db.prepare('INSERT INTO message VALUES (?,?,?,?)').run('msg_1', 'ses_old', 1765600000000, J({ role: 'user' }));
      db.prepare('INSERT INTO part VALUES (?,?,?,?)').run('prt_1', 'msg_1', 'ses_old', J({ type: 'text', text: 'fix the api' }));
      db.prepare('INSERT INTO message VALUES (?,?,?,?)').run('msg_2', 'ses_old', 1765600001000, J({ role: 'assistant', modelID: 'gpt-x' }));
      db.prepare('INSERT INTO part VALUES (?,?,?,?)').run('prt_2', 'msg_2', 'ses_old', J({ type: 'tool', callID: 'call_1', tool: 'read', state: { status: 'completed', input: { filePath: 'a.ts' }, output: 'x = 1' } }));
      db.prepare('INSERT INTO part VALUES (?,?,?,?)').run('prt_3', 'msg_2', 'ses_old', J({ type: 'text', text: 'Fixed.' }));
      // child (subagent) and archived sessions are not listed
      db.prepare('INSERT INTO session VALUES (?,?,?,?,?,?,?,?,?)').run('ses_child', 'p', 'ses_old', 'C:/work/api', '', 1, 2, null, null);
      db.prepare('INSERT INTO session VALUES (?,?,?,?,?,?,?,?,?)').run('ses_arch', 'p', null, 'C:/work/api', '', 1, 2, 3, null);
      // 2.x session, undo pending from msg_c
      db.prepare('INSERT INTO session_v2 VALUES (?,?,?,?,?,?,?,?,?)').run('ses_new', 'p', null, 'C:/work/web', 'New session - 2026', 1765700000000, 1765700009000, null, J({ messageID: 'msg_c' }));
      db.prepare('INSERT INTO session_message VALUES (?,?,?,?,?,?)').run('msg_a', 'ses_new', 'user', 1, 1765700000000, J({ text: 'add dark mode' }));
      db.prepare('INSERT INTO session_message VALUES (?,?,?,?,?,?)').run('msg_b', 'ses_new', 'assistant', 2, 1765700001000, J({ model: { id: 'claude-x' } }));
      db.prepare('INSERT INTO session_part VALUES (?,?,?,?,?)').run('msg_b', 0, 'ses_new', 'reasoning', J({ type: 'reasoning', text: 'css vars' }));
      db.prepare('INSERT INTO session_part VALUES (?,?,?,?,?)').run('msg_b', 1, 'ses_new', 'tool', J({ type: 'tool', id: 'call_9', name: 'edit', state: { status: 'error', input: { path: 'b.css' }, error: 'denied' } }));
      db.prepare('INSERT INTO session_part VALUES (?,?,?,?,?)').run('msg_b', 2, 'ses_new', 'text', J({ type: 'text', text: 'Done.' }));
      db.prepare('INSERT INTO session_message VALUES (?,?,?,?,?,?)').run('msg_c', 'ses_new', 'user', 3, 1765700002000, J({ text: 'undone prompt' }));
      db.close();

      const oc = require(${JSON.stringify(path.join(SRC, 'harnesses', 'opencode.js'))});
      const io = require(${JSON.stringify(path.join(SRC, 'harnesses', 'io.js'))});
      const files = oc.listTranscripts();
      const rows = files.map((f) => oc.readSessionFile(f, 'opencode/db'));
      const byId = Object.fromEntries(rows.map((r) => [r.sessionId, r]));
      const v = (sid) => oc.toViewerEntries(oc.readEntries(files.find((f) => f.endsWith('::' + sid))));
      const fOld = files.find((f) => f.endsWith('::ses_old'));
      console.log(JSON.stringify({
        ids: rows.map((r) => r.sessionId).sort(),
        oldRow: { p: byId.ses_old.projectPath, t: byId.ses_old.aiTitle, s: byId.ses_old.summary, n: byId.ses_old.messageCount },
        newRow: { t: byId.ses_new.aiTitle, n: byId.ses_new.messageCount },
        oldView: v('ses_old').map((e) => e.type + ':' + e.message.content.map((c) => c.type).join('+')),
        oldResult: v('ses_old')[2].message.content[0],
        newView: v('ses_new').map((e) => e.type + ':' + e.message.content.map((c) => c.type).join('+')),
        newErr: v('ses_new')[2].message.content[0].is_error,
        mtime: io.statOf(fOld).mtimeMs,
        launch: [oc.buildLaunchArgs({ sessionId: 'ses_old', isNew: false, options: { dangerouslySkipPermissions: true } }), oc.buildLaunchArgs({ sessionId: 'x', isNew: true })],
        match: oc.matchesLaunch(oc.readLaunchSignals(fOld), { projectPath: 'C:\\\\work\\\\api', spawnedAt: 1765600000000 }),
        noMatch: oc.matchesLaunch(oc.readLaunchSignals(fOld), { projectPath: 'C:\\\\work\\\\api', spawnedAt: 1765600100000 }),
      }));
    `, dir);
    assert.deepEqual(out.ids, ['ses_new', 'ses_old']);
    assert.equal(out.oldRow.t, 'Fix api');
    assert.equal(out.oldRow.s, 'fix the api');
    assert.equal(out.newRow.t, null, 'the default "New session" title is not used');
    assert.equal(out.newRow.n, 2, 'the undone prompt is not counted');
    assert.deepEqual(out.oldView, ['user:text', 'assistant:tool_use+text', 'user:tool_result']);
    assert.equal(out.oldResult.content, 'x = 1');
    assert.deepEqual(out.newView, ['user:text', 'assistant:thinking+tool_use+text', 'user:tool_result']);
    assert.equal(out.newErr, true);
    assert.equal(out.mtime, 1765600005000);
    assert.deepEqual(out.launch, [['-s', 'ses_old', '--auto'], []]);
    assert.equal(out.match, true);
    assert.equal(out.noMatch, false);
    if (process.platform === 'win32') assert.equal(out.oldRow.p, 'C:\\work\\api');
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
