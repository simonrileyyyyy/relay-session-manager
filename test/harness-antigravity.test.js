const test = require('node:test');
const assert = require('node:assert/strict');
const agy = require('../src/harnesses/antigravity');

// Shapes as agy 1.5.30 writes them to transcript_full.jsonl
const STEPS = [
  { step_index: 0, source: 'USER_EXPLICIT', type: 'USER_INPUT', status: 'DONE', created_at: '2026-12-14T19:05:36Z',
    content: '<USER_REQUEST>\nRead server.js and check it.\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: x.\n</ADDITIONAL_METADATA>' },
  { step_index: 1, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:36Z', model: 'gemini-4-hydrogen-high',
    tool_calls: [{ name: 'read_file', args: { Path: 'C:\\demo\\server.js' } }] },
  { step_index: 2, source: 'MODEL', type: 'GENERIC', status: 'DONE', created_at: '2026-12-14T19:05:39Z',
    content: 'Created At: a\nCompleted At: b\nShowing lines 1-2 of 2\n1: const http = 1;' },
  { step_index: 3, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:40Z',
    tool_calls: [{ name: 'run_command', args: { CommandLine: 'node --check server.js', toolSummary: 'Syntax check' } }] },
  { step_index: 4, source: 'MODEL', type: 'GENERIC', status: 'DONE', exit_code: 1, created_at: '2026-12-14T19:05:42Z',
    content: 'Created At: a\nCompleted At: b\nCommand exited with code 1.\n\nSyntaxError' },
  { step_index: 5, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:43Z',
    tool_calls: [{ name: 'edit_file', args: { Path: 'C:\\demo\\server.js', Target: 'a', Replacement: 'b' } }] },
  { step_index: 6, source: 'MODEL', type: 'GENERIC', status: 'RUNNING', created_at: '2026-12-14T19:05:48Z' },
  { step_index: 7, source: 'SYSTEM', type: 'EPHEMERAL_MESSAGE', status: 'DONE', content: 'reminder' },
];

test('antigravity: user text is unwrapped from agy\'s tags', () => {
  assert.equal(agy.userText(STEPS[0].content), 'Read server.js and check it.');
  assert.equal(agy.resultText(STEPS[2].content), 'Showing lines 1-2 of 2\n1: const http = 1;');
  assert.equal(agy.plainLinks('I read [server.js](file:///C:/x/server.js).').replace(/\\/g, '/'), 'I read `C:/x/server.js`.');
});

test('antigravity: steps become chat records; results pair in call order', () => {
  const e = agy.toViewerEntries(STEPS);
  assert.deepEqual(e.map((x) => x.type + ':' + x.message.content.map((c) => c.type + (c.name ? '/' + c.name : '')).join('+')),
    ['user:text', 'assistant:tool_use/Read', 'user:tool_result', 'assistant:tool_use/Bash', 'user:tool_result', 'assistant:tool_use/Edit']);
  assert.equal(e[1].message.content[0].input.file_path, 'C:\\demo\\server.js');
  assert.equal(e[2].message.content[0].tool_use_id, e[1].message.content[0].id);
  assert.equal(e[3].message.content[0].input.command, 'node --check server.js');
  assert.equal(e[4].message.content[0].is_error, true);           // exit code 1
  assert.deepEqual(e[5].message.content[0].input, { file_path: 'C:\\demo\\server.js', old_string: 'a', new_string: 'b' });
  // the edit is still RUNNING: no result yet, so the chat shows it as working
  assert.equal(e.length, 6);
});

test('antigravity: a new user message closes calls that never got a result', () => {
  const e = agy.toViewerEntries([
    STEPS[0], STEPS[1],
    { step_index: 2, source: 'USER_EXPLICIT', type: 'USER_INPUT', status: 'DONE', content: '<USER_REQUEST>\nstop\n</USER_REQUEST>' },
    { step_index: 3, source: 'MODEL', type: 'GENERIC', status: 'DONE', content: 'late output' },
  ]);
  assert.deepEqual(e.map((x) => x.type), ['user', 'assistant', 'user']);
});

test('antigravity: paths, launch args and launch matching', () => {
  const p = agy.uriToPath('file:///C:/Users/x/proj');
  assert.equal(p.replace(/\\/g, '/'), 'C:/Users/x/proj');
  assert.equal(agy.sessionIdFromPath('C:\\h\\brain\\abc-123\\.system_generated\\logs\\transcript_full.jsonl'), 'abc-123');
  assert.equal(agy.folderForWatchPath(['abc', '.system_generated', 'logs', 'transcript_full.jsonl']), 'antigravity/brain');
  assert.equal(agy.folderForWatchPath(['abc', '.system_generated', 'steps', '4']), null);
  assert.deepEqual(agy.buildLaunchArgs({ sessionId: 'tmp', isNew: true }), []);
  assert.deepEqual(agy.buildLaunchArgs({ sessionId: 'c1', isNew: false, options: { permissionMode: 'plan' } }), ['--conversation', 'c1', '--mode', 'plan']);
  assert.deepEqual(agy.buildLaunchArgs({ sessionId: 'x', isNew: true, options: { dangerouslySkipPermissions: true } }), ['--dangerously-skip-permissions']);
  assert.equal(agy.needsIdDetection({ isNew: true }), true);
  const at = Date.parse('2026-12-14T19:05:30Z');
  assert.equal(agy.matchesLaunch({ sessionId: 'c1', cwd: 'C:\\proj', createdAt: at + 6000 }, { projectPath: 'c:\\proj', spawnedAt: at }), true);
  assert.equal(agy.matchesLaunch({ sessionId: 'c1', cwd: 'C:\\other', createdAt: at + 6000 }, { projectPath: 'C:\\proj', spawnedAt: at }), false);
  assert.equal(agy.matchesLaunch({ sessionId: 'c0', cwd: 'C:\\proj', createdAt: at - 60000 }, { projectPath: 'C:\\proj', spawnedAt: at }), false);
});
