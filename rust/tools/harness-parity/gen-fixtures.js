// Writes the synthetic agent data the harness parity test runs on:
//   src/m_harnesses/testdata/parity/full/...   (one folder per agent home)
// Everything is made up here; nothing is read from a real agent folder.
// SQLite databases are stored as <name>.sql and built by the materializer
// (tools/harness-parity/dump.js on the JS side, parity_tests.rs on the Rust side).
//
//   node tools/harness-parity/gen-fixtures.js
'use strict';
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');

const OUT = path.join(__dirname, '..', '..', 'src', 'm_harnesses', 'testdata', 'parity', 'full');
fs.rmSync(OUT, { recursive: true, force: true });
const W = (rel, body) => {
  const f = path.join(OUT, ...rel.split('/'));
  fs.mkdirSync(path.dirname(f), { recursive: true });
  fs.writeFileSync(f, body);
};
const jsonl = (rows, trailingNewline = true) => rows.map((r) => (typeof r === 'string' ? r : JSON.stringify(r))).join('\n') + (trailingNewline ? '\n' : '');
const q = (v) => (v == null ? 'NULL' : typeof v === 'number' ? String(v) : "'" + String(v).replace(/'/g, "''") + "'");
const J = JSON.stringify;
const LONG = 'Refactor the payment module so that every currency conversion goes through one helper, then add tests for rounding 😀 edge cases please';

W('home/.keep', '');
W('appdata/.keep', '');

// ---------------- codex ----------------
{
  const ID1 = '01a03f6c-fdf9-7c83-86e3-c388f81d7650';
  const ID2 = '01a03f6c-fdf9-7c83-86e3-c388f81d7651';
  const ID3 = '01a03f6c-fdf9-7c83-86e3-c388f81d7652';
  const ID4 = '01a03f6c-fdf9-7c83-86e3-c388f81d7653';
  const ID5 = '01a03f6c-fdf9-7c83-86e3-c388f81d7654';
  const ID6 = '01a03f6c-fdf9-7c83-86e3-c388f81d7655';
  const ID7 = '01a03f6c-fdf9-7c83-86e3-c388f81d7656';
  const ID8 = '01A03F6C-FDF9-7C83-86E3-C388F81D7657';
  const day = 'codex/sessions/2026/11/20/';
  const meta = (extra) => ({ timestamp: '2026-11-20T10:00:00.000Z', type: 'session_meta', payload: { session_id: 'lineage', id: 'lineage', cwd: 'C:\\work\\codex-app', cli_version: '0.149.1', originator: 'codex_cli_rs', timestamp: '2026-11-20T10:00:00.000Z', ...extra } });
  const msg = (ts, role, content) => ({ timestamp: ts, type: 'response_item', payload: { type: 'message', role, content } });
  const main = [
    meta({}),
    { timestamp: '2026-11-20T10:00:00.100Z', type: 'event_msg', payload: { type: 'task_started', turn_id: 't1' } },
    msg('2026-11-20T10:00:01.000Z', 'developer', [{ type: 'input_text', text: '<permissions instructions>…' }]),
    msg('2026-11-20T10:00:01.100Z', 'user', [{ type: 'input_text', text: '<environment_context>\n  <cwd>C:\\work\\codex-app</cwd>\n</environment_context>' }]),
    msg('2026-11-20T10:00:02.000Z', 'user', [{ type: 'input_text', text: LONG }, { type: 'input_image', image_url: 'data:x' }]),
    { timestamp: '2026-11-20T10:00:02.500Z', type: 'event_msg', payload: { type: 'user_message', message: LONG } },
    { timestamp: '2026-11-20T10:00:03.000Z', type: 'response_item', payload: { type: 'reasoning', summary: [{ type: 'summary_text', text: 'Looking at ' }, { type: 'summary_text', text: 'payments.rs' }], encrypted_content: 'zzz' } },
    { timestamp: '2026-11-20T10:00:03.500Z', type: 'response_item', payload: { type: 'reasoning', summary: [], encrypted_content: 'zzz' } },
    { timestamp: '2026-11-20T10:00:04.000Z', type: 'response_item', payload: { type: 'function_call', name: 'shell', arguments: '{"command":["rg","convert"]}', call_id: 'call_1' } },
    { timestamp: '2026-11-20T10:00:05.000Z', type: 'response_item', payload: { type: 'function_call_output', call_id: 'call_1', output: 'src/payments.rs:12: fn convert()' } },
    { timestamp: '2026-11-20T10:00:06.000Z', type: 'response_item', payload: { type: 'custom_tool_call', name: 'apply_patch', input: '*** Begin Patch\n*** End Patch', call_id: 'call_2', status: 'completed' } },
    { timestamp: '2026-11-20T10:00:07.000Z', type: 'response_item', payload: { type: 'custom_tool_call_output', call_id: 'call_2', output: [{ type: 'output_text', text: 'Done!' }, { type: 'other' }] } },
    { timestamp: '2026-11-20T10:00:07.500Z', type: 'response_item', payload: { type: 'function_call', arguments: { raw: true }, id: 'fc_9' } },
    { timestamp: '2026-11-20T10:00:07.600Z', type: 'response_item', payload: { type: 'function_call_output', id: 'fc_9', output: { content: 'not text' } } },
    '{"timestamp":"2026-11-20T10:00:07.700Z","type":"response_item","payload":{"type":"message","ro',
    msg('2026-11-20T10:00:08.000Z', 'assistant', [{ type: 'output_text', text: 'Moved all conversions into money::convert.' }]),
    { timestamp: '2026-11-20T10:00:08.500Z', type: 'event_msg', payload: { type: 'agent_message', message: 'Moved all conversions into money::convert.' } },
    msg('2026-11-20T10:00:09.000Z', 'user', 'thanks — résumé ✓'),
    msg('2026-11-20T10:00:09.500Z', 'user', [{ type: 'input_text', text: '' }]),
    { timestamp: '2026-11-20T10:05:00.000Z', type: 'turn_context', payload: { cwd: 'C:\\work\\codex-app', model: 'gpt-5' } },
    msg('2026-11-20T10:06:00.000Z', 'user', [{ type: 'input_text', text: '<turn_aborted>\n</turn_aborted>' }]),
  ];
  W(day + `rollout-2026-11-20T10-00-00-${ID1}.jsonl`, jsonl(main, false));
  // the same conversation compressed, with a different id
  fs.writeFileSync(path.join(OUT, ...(day + `rollout-2026-11-20T11-00-00-${ID2}.jsonl.zst`).split('/')), zlib.zstdCompressSync(Buffer.from(jsonl(main.map((l) => (typeof l === 'string' ? l : JSON.parse(JSON.stringify(l).replace(/C:\\\\work\\\\codex-app/g, 'C:\\\\work\\\\codex-zst'))))))));
  // sub-agent thread: never listed as a session
  W(day + `rollout-2026-11-20T12-00-00-${ID3}.jsonl`, jsonl([meta({ thread_source: 'subagent', parent_thread_id: 'p' }), msg('2026-11-20T12:00:01.000Z', 'user', [{ type: 'input_text', text: 'sub task' }])]));
  // no cwd
  W(day + `rollout-2026-11-20T13-00-00-${ID4}.jsonl`, jsonl([{ timestamp: '2026-11-20T13:00:00.000Z', type: 'session_meta', payload: { id: 'x' } }, msg('2026-11-20T13:00:01.000Z', 'user', [{ type: 'input_text', text: 'hello' }])]));
  // no user turn
  W(day + `rollout-2026-11-20T14-00-00-${ID5}.jsonl`, jsonl([meta({}), msg('2026-11-20T14:00:01.000Z', 'assistant', [{ type: 'output_text', text: 'hi' }])]));
  // a fork Relay started, tagged; first line has no timestamp in the payload
  W(day + `rollout-2026-11-20T15-00-00-${ID6}.jsonl`, jsonl([
    { timestamp: '2026-11-20T15:00:00.000Z', type: 'session_meta', payload: { id: 'x', cwd: 'C:\\work\\codex-app', originator: 'relay_abc123', forked_from_id: ID1 } },
    msg('2026-11-20T15:00:01.000Z', 'user', [{ type: 'input_text', text: 'continue from the fork' }]),
  ]));
  // a file with no timestamps at all (dates fall back to the file)
  W(day + `rollout-2026-11-20T16-00-00-${ID7}.jsonl`, jsonl([
    { type: 'session_meta', payload: { cwd: 'C:\\work\\codex-app' } },
    { type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'text', text: 'no dates here' }] } },
  ]));
  // upper-case uuid in the name
  W(day + `rollout-2026-11-20T17-00-00-${ID8}.jsonl`, jsonl([meta({}), msg('2026-11-20T17:00:01.000Z', 'user', [{ type: 'input_text', text: 'upper case id' }])]));
  W(day + 'rollout-not-a-session.jsonl', jsonl([meta({})]));
  W(day + 'notes.txt', 'x');
  W('codex/sessions/2026/11/21/' + `rollout-2026-11-21T09-00-00-01a03f6c-fdf9-7c83-86e3-c388f81d7660.jsonl`, jsonl([
    { timestamp: '2026-11-21T09:00:00.000Z', type: 'session_meta', payload: { cwd: '/home/u/linux-proj', agent_nickname: '' } },
    msg('2026-11-21T09:00:01.000Z', 'user', [{ type: 'input_text', text: '  leading spaces kept  ' }]),
    msg('2026-11-21T09:00:02.000Z', 'assistant', 'string content'),
  ]));
  W('codex/sessions/2026/11/notes/.keep', '');
  W('codex/sessions/2026/1/05/.keep', '');
  W('codex/sessions/misc/.keep', '');
  W('codex/session_index.jsonl', jsonl([
    { id: ID1, thread_name: 'Payment helper', updated_at: '2026-11-20T10:01:00Z' },
    { id: ID2, thread_name: 'Old name', updated_at: '2026-11-20T10:01:00Z' },
    { id: ID2, thread_name: '  New name  ', updated_at: '2026-11-20T10:02:00Z' },
    { id: ID6, thread_name: 'Cleared', updated_at: '2026-11-20T10:02:00Z' },
    { id: ID6, thread_name: '   ', updated_at: '2026-11-20T10:03:00Z' },
    'not json',
    { id: 5, thread_name: 'bad id' },
  ]));
  W('codex/models_cache.json', J({ models: [
    { slug: 'gpt-5', display_name: 'GPT-5', supported_reasoning_levels: [{ effort: 'low' }, { effort: 'high' }, 'xhigh', { effort: '' }, 3], default_reasoning_level: 'high', visibility: 'list' },
    { slug: 'gpt-5-mini', supported_reasoning_levels: 'none', visibility: 'hide' },
    { slug: '', display_name: 'empty' },
    null,
  ] }));
}

// ---------------- gemini ----------------
{
  const base = 'gemini/.gemini/tmp/';
  W(base + 'my-app/.project_root', 'C:\\work\\my-app\n');
  const SID = '9b1c0d2e-1111-4222-8333-444455556666';
  W(base + 'my-app/chats/session-2026-12-13T10-00-9b1c0d2e.jsonl', jsonl([
    { sessionId: SID, projectHash: 'e3b0', startTime: '2026-12-13T10:00:00.000Z', lastUpdated: '2026-12-13T10:00:00.000Z' },
    { id: 'm1', timestamp: '2026-12-13T10:01:00.000Z', type: 'user', content: [{ text: 'Fix the login bug' }] },
    { id: 'm2', timestamp: '2026-12-13T10:02:00.000Z', type: 'gemini', content: 'Looking…', model: 'gemini-2.5-pro' },
    { id: 'm2', timestamp: '2026-12-13T10:02:00.000Z', type: 'gemini', content: 'Patched auth.ts.', model: 'gemini-2.5-pro',
      thoughts: [{ subject: 'Plan', description: 'read auth.ts' }, { subject: '', description: 'second' }, {}],
      toolCalls: [{ id: 'tc-1', name: 'read_file', displayName: 'ReadFile', args: { file_path: 'auth.ts' }, status: 'success',
        result: [{ functionResponse: { id: 'tc-1', name: 'read_file', response: { output: 'export const x = 1' } } }] },
      { id: 'tc-2', name: 'run_shell', args: { command: 'npm test' }, status: 'error', result: [{ functionResponse: { response: { error: 'exit 1' } } }] },
      { id: 'tc-3', name: 'write_file', status: 'cancelled', resultDisplay: 'User cancelled' },
      { id: 'tc-4', name: 'glob', status: 'success', result: [{ functionResponse: { response: { files: ['a', 'b'] } } }, { text: 'more' }] },
      { id: 'tc-5', name: 'pending_tool', status: 'executing' }] },
    { id: 'm3', timestamp: '2026-12-13T10:03:00.000Z', type: 'user', content: 'Also add tests' },
    { id: 'm4', timestamp: '2026-12-13T10:04:00.000Z', type: 'gemini', content: 'Added tests.' },
    { $rewindTo: 'm3' },
    { $set: { lastUpdated: '2026-12-13T10:05:00.000Z', summary: 'Fix login bug' } },
    { $patch: { updates: [{ id: 'm2', toolCalls: [{ id: 'tc-1', result: [{ text: 'masked-output' }] }, { id: 'tc-9', name: 'late', status: 'success', result: 'plain string' }] }, { id: 'nope', content: 'x' }] } },
    { id: 'm5', timestamp: '2026-12-13T10:06:00.000Z', type: 'info', content: 'switched model' },
    { id: 'm6', timestamp: '2026-12-13T10:07:00.000Z', type: 'error', content: 'Quota exceeded' },
    { id: 'm7', timestamp: '2026-12-13T10:08:00.000Z', type: 'user', content: 'shown text', displayContent: [{ text: 'what I typed' }] },
    { id: 'm8', timestamp: '2026-12-13T10:09:00.000Z', type: 'gemini', content: [{ text: 'part one ' }, 'part two'] },
    { id: 'm9', timestamp: '2026-12-13T10:10:00.000Z', type: 'user', content: 'to be removed' },
    { id: 'm10', timestamp: '2026-12-13T10:11:00.000Z', type: 'gemini', content: 'reordered first' },
    { $patch: { removeIds: ['m9'], orderIds: ['m10', 'm1'] } },
    'broken {',
  ]));
  // legacy single-object session
  W(base + 'my-app/chats/session-2026-12-01T09-00-aaaabbbb.json', J({
    sessionId: 'aaaabbbb-0000-4000-8000-000000000001', startTime: '2026-12-01T09:00:00.000Z', lastUpdated: '2026-12-01T09:30:00.000Z',
    messages: [
      { id: 'a', timestamp: '2026-12-01T09:01:00.000Z', type: 'user', content: 'legacy question' },
      { id: 'b', timestamp: '2026-12-01T09:02:00.000Z', type: 'gemini', content: 'legacy answer' },
    ],
  }));
  // only an info line: not a session
  W(base + 'my-app/chats/session-2026-12-02T09-00-cccccccc.jsonl', jsonl([
    { sessionId: 'cccccccc-0000-4000-8000-000000000002', startTime: '2026-12-02T09:00:00.000Z' },
    { id: 'i1', timestamp: '2026-12-02T09:00:01.000Z', type: 'info', content: 'hello' },
  ]));
  // no metadata line: the id comes from nowhere
  W(base + 'my-app/chats/session-2026-12-03T09-00-dddddddd.jsonl', jsonl([
    { id: 'u1', timestamp: '2026-12-03T09:00:01.000Z', type: 'user', content: 'orphan' },
  ]));
  // no dates at all: created/modified from the metadata, then the file
  W(base + 'my-app/chats/session-2026-12-04T09-00-eeeeeeee.jsonl', jsonl([
    { sessionId: 'eeeeeeee-0000-4000-8000-000000000004' },
    { id: 'u1', type: 'user', content: 'undated' },
  ]));
  // subagent transcript one level deeper: not listed
  W(base + 'my-app/chats/' + SID + '/session-sub.jsonl', jsonl([{ sessionId: 'sub' }, { id: 'x', type: 'user', content: 'sub' }]));
  W(base + 'my-app/chats/notes.md', 'x');
  // a slug without .project_root: its folder has no project
  W(base + 'orphan-slug/chats/session-2026-12-05T09-00-ffffffff.jsonl', jsonl([
    { sessionId: 'ffffffff-0000-4000-8000-000000000005' },
    { id: 'u1', timestamp: '2026-12-05T09:00:01.000Z', type: 'user', content: 'no project' },
  ]));
  W(base + 'no-chats/.project_root', 'C:\\work\\nothing');
}

// ---------------- opencode ----------------
{
  const schema = `
CREATE TABLE session (id TEXT PRIMARY KEY, project_id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, revert TEXT);
CREATE TABLE message (id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT);
CREATE TABLE part (id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT, data TEXT);
CREATE TABLE session_v2 (id TEXT PRIMARY KEY, project_id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INTEGER, time_updated INTEGER, time_archived INTEGER, revert TEXT);
CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT, type TEXT, seq INTEGER, time_created INTEGER, data TEXT);
CREATE TABLE session_part (message_id TEXT, ordinal INTEGER, session_id TEXT, type TEXT, data TEXT);
`;
  const ins = (t, vals) => `INSERT INTO ${t} VALUES (${vals.map(q).join(',')});\n`;
  let sql = schema;
  sql += ins('session', ['ses_old_api', 'p', null, 'C:/work/api', 'Fix api', 1765600000000, 1765600005000, null, null]);
  sql += ins('message', ['msg_1', 'ses_old_api', 1765600000000, J({ role: 'user' })]);
  sql += ins('part', ['prt_1', 'msg_1', 'ses_old_api', J({ type: 'text', text: 'fix the api' })]);
  sql += ins('part', ['prt_1b', 'msg_1', 'ses_old_api', J({ type: 'file', url: 'x' })]);
  sql += ins('message', ['msg_2', 'ses_old_api', 1765600001000, J({ role: 'assistant', modelID: 'gpt-x' })]);
  sql += ins('part', ['prt_2', 'msg_2', 'ses_old_api', J({ type: 'tool', callID: 'call_1', tool: 'read', state: { status: 'completed', input: { filePath: 'a.ts' }, output: 'x = 1' } })]);
  sql += ins('part', ['prt_3', 'msg_2', 'ses_old_api', J({ type: 'text', text: 'Fixed.' })]);
  sql += ins('part', ['prt_4', 'msg_2', 'ses_old_api', J({ type: 'tool', id: 'p4', tool: 'bash', state: { status: 'error', input: { command: 'ls' } } })]);
  sql += ins('part', ['prt_5', 'msg_2', 'ses_old_api', J({ type: 'tool', callID: 'call_5', state: { status: 'running', input: {} } })]);
  sql += ins('part', ['prt_6', 'msg_2', 'ses_old_api', J({ type: 'tool', callID: 'call_6', tool: 'list', state: { status: 'completed', output: [{ type: 'text', text: 'a' }, { type: 'file', uri: 'file:///b' }, { type: 'image' }] } })]);
  sql += ins('part', ['prt_7', 'msg_2', 'ses_old_api', J({ type: 'reasoning', text: 'thinking hard' })]);
  sql += ins('part', ['prt_8', 'msg_2', 'ses_old_api', J({ type: 'step-start' })]);
  sql += ins('part', ['prt_9', 'msg_2', 'ses_old_api', 'not json']);
  sql += ins('message', ['msg_3', 'ses_old_api', 1765600002000, J({ role: 'system' })]);
  sql += ins('session', ['ses_child', 'p', 'ses_old_api', 'C:/work/api', '', 1, 2, null, null]);
  sql += ins('session', ['ses_arch', 'p', null, 'C:/work/api', '', 1, 2, 3, null]);
  sql += ins('session', ['ses_nodir', 'p', null, null, 'x', 1765600000000, 1765600005000, null, null]);
  sql += ins('message', ['msg_nd', 'ses_nodir', 1765600000000, J({ role: 'user' })]);
  sql += ins('part', ['prt_nd', 'msg_nd', 'ses_nodir', J({ type: 'text', text: 'no dir' })]);
  sql += ins('session', ['ses_empty', 'p', null, 'C:/work/api', '', 1765600000000, null, null, null]);
  sql += ins('session_v2', ['ses_new_web', 'p', null, 'C:/work/web', 'New session - 2026', 1765700000000, 1765700009000, null, J({ messageID: 'msg_c' })]);
  sql += ins('session_message', ['msg_a', 'ses_new_web', 'user', 1, 1765700000000, J({ text: 'add dark mode' })]);
  sql += ins('session_message', ['msg_b', 'ses_new_web', 'assistant', 2, 1765700001000, J({ model: { id: 'claude-x' } })]);
  sql += ins('session_part', ['msg_b', 0, 'ses_new_web', 'reasoning', J({ type: 'reasoning', text: 'css vars' })]);
  sql += ins('session_part', ['msg_b', 1, 'ses_new_web', 'tool', J({ type: 'tool', id: 'call_9', name: 'edit', state: { status: 'error', input: '{"path":"b.css"}', error: 'denied' } })]);
  sql += ins('session_part', ['msg_b', 2, 'ses_new_web', 'text', J({ type: 'text', text: 'Done.' })]);
  sql += ins('session_part', ['msg_b', 3, 'ses_new_web', 'tool', J({ type: 'tool', id: 'call_10', name: 'read', state: { status: 'completed', input: 'not json', content: [{ type: 'text', text: 'file body' }] } })]);
  sql += ins('session_message', ['msg_b2', 'ses_new_web', 'assistant', 3, 1765700001500, J({ model: { name: 'no id' }, content: 'inline string content' })]);
  sql += ins('session_message', ['msg_b3', 'ses_new_web', 'assistant', 4, 1765700001600, J({ content: [{ type: 'text', text: 'inline array' }] })]);
  sql += ins('session_message', ['msg_c', 'ses_new_web', 'user', 5, 1765700002000, J({ text: 'undone prompt' })]);
  // an id in both schemas: 2.x wins
  sql += ins('session', ['ses_both_x', 'p', null, 'C:/work/both', 'v1 title', 1765800000000, 1765800001000, null, null]);
  sql += ins('session_v2', ['ses_both_x', 'p', null, 'C:/work/both', 'v2 title', 1765800000000, 1765800002000, null, null]);
  sql += ins('session_message', ['msg_x', 'ses_both_x', 'user', 1, 1765800000000, J({ text: 'both schemas' })]);
  W('xdg/opencode/opencode.db.sql', sql);
  let sql2 = schema;
  sql2 += ins('session', ['ses_beta_ch', 'p', null, '/home/u/proj', 'Beta channel', 1765900000000, 1765900001000, null, null]);
  sql2 += ins('message', ['msg_be', 'ses_beta_ch', 1765900000000, J({ role: 'user' })]);
  sql2 += ins('part', ['prt_be', 'msg_be', 'ses_beta_ch', J({ type: 'text', text: 'beta prompt' })]);
  W('xdg/opencode/opencode-beta.db.sql', sql2);
  W('xdg/opencode/other.db.sql', schema);
}

// ---------------- amp ----------------
{
  W('local/amp/logs/threads/T-11111111.log', 'log');
  W('local/amp/logs/cli.log', 'log');
  W('amp/bin/threads.json', J({ threads: [
    { id: 'T-11111111', title: 'Fix flaky test', updated: '2026-12-10T08:00:00.000Z', tree: 'file:///C:/work/amp-app', messageCount: 6 },
    { id: 'T-22222222', title: '', updated: '2026-12-11T08:00:00Z', tree: 'file:///C:/work/amp%20space', messageCount: 0 },
    { id: 'T-33333333', title: '  Remote only  ', updated: '2026-12-12T08:00:00Z', tree: null, messageCount: 2 },
    { id: 'T-44444444', title: 'Plain tree', updated: '2026-12-12T09:00:00+02:00', tree: 'C:\\work\\plain' },
    { title: 'no id' },
  ] }));
  W('amp/bin/export-T-11111111.json', J({ thread: { id: 'T-11111111', messages: [
    { role: 'user', createdAt: '2026-12-10T07:59:00Z', content: [{ type: 'text', text: 'list files' }] },
    { role: 'assistant', createdAt: 1765353541000, content: [{ type: 'thinking', thinking: 'use read' }, { type: 'tool_use', id: 't1', name: 'read', input: { path: '.' } }, { type: 'thinking', text: 'alt thinking' }, { type: 'text', text: '' }] },
    { role: 'user', content: [{ type: 'tool_result', toolUseID: 't1', run: { status: 'done', result: ['a.js', { text: 'b.js' }, { content: 'c.js' }, 7] } }] },
    { role: 'user', content: [{ type: 'tool_result', tool_use_id: 't2', content: { files: 1 }, is_error: true }, { type: 'text', text: 'and this' }] },
    { role: 'user', content: [{ type: 'tool_result', toolUseID: 't3', run: { status: 'error', result: 'boom' } }] },
    { role: 'assistant', content: 'One file.' },
    { role: 'system', content: 'ignored' },
  ] } }));
  W('amp/bin/md-T-22222222.md', '# Thread\n\nmarkdown body\n');
  W('amp/bin/amp.cmd', [
    '@echo off',
    'setlocal',
    'if "%2"=="list" goto list',
    'if "%2"=="export" goto export',
    'if "%2"=="markdown" goto md',
    'exit /b 1',
    ':list',
    'type "%~dp0threads.json"',
    'exit /b 0',
    ':export',
    'if not exist "%~dp0export-%3.json" exit /b 1',
    'type "%~dp0export-%3.json"',
    'exit /b 0',
    ':md',
    'if not exist "%~dp0md-%3.md" exit /b 1',
    'type "%~dp0md-%3.md"',
    'exit /b 0',
    '',
  ].join('\r\n'));
}

// ---------------- kiro ----------------
{
  let sql = 'CREATE TABLE conversations_v2 (key TEXT, conversation_id TEXT, value TEXT, created_at INTEGER, updated_at INTEGER);\n';
  const ins = (vals) => `INSERT INTO conversations_v2 VALUES (${vals.map(q).join(',')});\n`;
  const state1 = { conversation_id: 'conv-0001', history: [
    { user: { content: { Prompt: { prompt: 'list files' } }, timestamp: '2026-12-01T10:00:00Z' },
      assistant: { ToolUse: { message_id: 'm1', content: 'Let me look.', tool_uses: [{ id: 'tu1', name: 'fs_read', orig_name: 'fsRead', args: { path: '.' } }, { id: 'tu2', name: 'shell', orig_args: { cmd: 'ls' } }] } },
      request_metadata: { model_id: 'claude-x' } },
    { user: { content: { ToolUseResults: { tool_use_results: [
      { tool_use_id: 'tu1', content: [{ Text: 'a.txt' }], status: 'Success' },
      { tool_use_id: 'tu2', content: [{ Json: { stdout: 'out', stderr: 'err', exit_status: '0' } }, { Json: { exit_status: '1' } }, 'raw'], status: 'Error' },
      { tool_use_id: 'tu3', content: 'not array' },
    ] } } },
      assistant: { Response: { message_id: 'm2', content: 'One file: a.txt' } } },
    { user: { content: { CancelledToolUses: { prompt: 'stop' } } }, assistant: { Response: { content: '' } } },
    { user: { content: { Prompt: { prompt: '  second prompt  ' } }, timestamp: '2026-12-01T10:05:00Z' } },
  ] };
  sql += ins(['C:\\work\\app', 'conv-0001', J(state1), 1764583200000, 1764583260000]);
  sql += ins(['C:\\work\\secs', 'conv-0002', J({ history: [{ user: { content: { Prompt: { prompt: 'seconds based' } } } }] }), 1764583200, null]);
  sql += ins(['C:\\work\\dates', 'conv-0003', J({ history: [{ user: { content: { Prompt: { prompt: 'string dates' } } } }] }), '2026-12-02T10:00:00Z', '2026-12-02T11:00:00Z']);
  sql += ins([null, 'conv-0004', J({ history: [{ user: { content: { Prompt: { prompt: 'no dir' } } } }] }), 1764583200000, 1764583260000]);
  sql += ins(['C:\\work\\app', 'conv-0005', J({ history: [{ assistant: { Response: { content: 'no prompt' } } }] }), 1764583200000, 1764583260000]);
  sql += ins(['C:\\work\\app', 'conv-0006', 'not json', 1764583200000, 1764583260000]);
  sql += ins(['C:\\work\\app', null, '{}', 1, 1]);
  W('local/kiro-cli/data.sqlite3.sql', sql);
}

// ---------------- cursor ----------------
{
  const cid = 'c0ffee00-1111-4222-8333-444455556666';
  const cid2 = 'c0ffee00-1111-4222-8333-444455556667';
  const cid3 = 'c0ffee00-1111-4222-8333-444455556668';
  W(`cursor/chats/abc123/${cid}/meta.json`, J({ schemaVersion: 1, createdAtMs: 1765600000000, updatedAtMs: 1765600100000, hasConversation: true, title: 'Add search', cwd: 'C:\\work\\blog' }));
  W('cursor/chats/abc123/sub-1/meta.json', J({ isSubagent: true, cwd: 'C:\\work\\blog' }));
  W(`cursor/chats/abc123/${cid2}/meta.json`, J({ createdAtMs: 1765600000000, hasConversation: true }));
  W(`cursor/chats/def456/${cid3}/meta.json`, J({ cwd: 'C:\\work\\other' }));
  W('cursor/chats/def456/broken/meta.json', '{');
  W('cursor/chats/def456/nometa/.keep', '');
  W(`cursor/projects/C-work-blog/agent-transcripts/${cid}/${cid}.jsonl`, jsonl([
    { role: 'user', message: { content: [{ type: 'text', text: 'add a search box' }] } },
    { role: 'assistant', message: { content: [{ type: 'text', text: 'Looking at the header.' }, { type: 'tool_use', name: 'read_file', input: { path: 'header.tsx' } }, { type: 'tool_use', id: 'own-id', name: 'edit' }] } },
    { type: 'turn_ended' },
    { role: 'assistant', message: { content: 'Added it.' } },
    { role: 'user', message: { content: '   ' } },
    { role: 'user', message: { content: 'string prompt' } },
    { role: 'assistant', message: {} },
  ]));
  W(`cursor/projects/C-work-blog/agent-transcripts/${cid2}/${cid2}.jsonl`, jsonl([{ role: 'user', message: { content: [{ type: 'text', text: 'no cwd' }] } }]));
  W(`cursor/projects/C-work-other/agent-transcripts/${cid3}/${cid3}.jsonl`, jsonl([
    { role: 'assistant', message: { content: [{ type: 'text', text: 'assistant first' }] } },
    { role: 'user', message: { content: [{ type: 'text', text: 'dates from file' }] } },
  ]));
  W('cursor/projects/C-work-blog/agent-transcripts/unknown-chat/unknown-chat.jsonl', jsonl([{ role: 'user', message: { content: 'x' } }]));
}

// ---------------- copilot ----------------
{
  const sid = '1b2c3d4e-0000-4000-8000-00000000abcd';
  const d = `copilot/session-state/${sid}/`;
  W(d + 'workspace.yaml', 'id: ' + sid + '\r\ncwd: C:\\work\\shop\r\nname: "Fix checkout"\r\nsummary: \'Summary text\'\r\ncreated_at: 2026-12-13T09:00:00Z\r\nupdated_at: 2026-12-13T09:30:00Z\r\nNotKey: x\r\n');
  W(d + 'events.jsonl', jsonl([
    { id: 'e1', timestamp: '2026-12-13T09:00:00Z', type: 'session.start', data: { sessionId: sid, context: { cwd: 'C:\\work\\shop' } } },
    { id: 'e2', timestamp: '2026-12-13T09:00:05Z', type: 'user.message', data: { content: 'fix the checkout total' } },
    { id: 'e3', timestamp: '2026-12-13T09:00:09Z', type: 'assistant.message', data: { model: 'gpt-x', content: 'Reading cart.ts', reasoningText: 'check rounding', toolRequests: [
      { toolCallId: 'tc1', name: 'view', arguments: { path: 'cart.ts' } },
      { toolCallId: 'tc2', name: 'bash', toolTitle: 'Run tests', arguments: '{"command":"npm test"}' },
      { toolCallId: 'tc3', name: 'grep', arguments: 'not json' },
      { toolCallId: 'tc4' },
    ] } },
    { id: 'e4', timestamp: '2026-12-13T09:00:10Z', type: 'tool.execution_complete', data: { toolCallId: 'tc1', success: true, result: { content: 'export const total = 1' } } },
    { id: 'e4b', timestamp: '2026-12-13T09:00:10Z', type: 'tool.execution_complete', data: { toolCallId: 'tc2', success: false, error: { message: 'tests failed' } } },
    { id: 'e4c', timestamp: '2026-12-13T09:00:10Z', type: 'tool.execution_complete', data: { toolCallId: 'tc3', result: { detailedContent: [{ text: 'match 1' }, 'match 2', { other: 1 }] } } },
    { id: 'e4d', type: 'tool.execution_complete', data: { toolCallId: 'tc4', success: true } },
    { id: 'e5', timestamp: '2026-12-13T09:00:12Z', type: 'assistant.message', data: { content: 'Fixed the rounding.' } },
    { id: 'e6', timestamp: '2026-12-13T09:00:13Z', type: 'assistant.message', data: { content: '' } },
    { id: 'e7', timestamp: '2026-12-13T09:00:14Z', type: 'session.info', data: { message: 'x' } },
  ]));
  const sid2 = '1b2c3d4e-0000-4000-8000-00000000abce';
  W(`copilot/session-state/${sid2}/events.jsonl`, jsonl([
    { id: 'e1', timestamp: '2026-12-14T09:00:00Z', type: 'session.resume', data: { context: { cwd: 'C:\\work\\from-events' } } },
    { id: 'e2', timestamp: '2026-12-14T09:00:05Z', type: 'user.message', data: { content: [{ text: 'array ' }, 'content'] } },
  ]));
  const sid3 = '1b2c3d4e-0000-4000-8000-00000000abcf';
  W(`copilot/session-state/${sid3}/workspace.yaml`, 'cwd: ""\n');
  W(`copilot/session-state/${sid3}/events.jsonl`, jsonl([{ id: 'e2', type: 'user.message', data: { content: 'no cwd anywhere' } }]));
  W('copilot/session-state/no-events/workspace.yaml', 'cwd: C:\\x\n');
  W('copilot/session-state/.lock', '');
}

// ---------------- antigravity ----------------
{
  const A = 'agy/';
  const c1 = '11111111-aaaa-4bbb-8ccc-000000000001';
  const c2 = '11111111-aaaa-4bbb-8ccc-000000000002';
  const c3 = '11111111-aaaa-4bbb-8ccc-000000000003';
  const c4 = '11111111-aaaa-4bbb-8ccc-000000000004';
  const c5 = '11111111-aaaa-4bbb-8ccc-000000000005';
  const logs = (c, f) => `${A}brain/${c}/.system_generated/logs/${f}`;
  W(logs(c1, 'transcript_full.jsonl'), jsonl([
    { step_index: 0, source: 'USER_EXPLICIT', type: 'USER_INPUT', status: 'DONE', created_at: '2026-12-14T19:05:36Z',
      content: '<USER_REQUEST>\nRead server.js and check it.\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: x.\n</ADDITIONAL_METADATA>' },
    { step_index: 1, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:36Z', model: 'gemini-4-hydrogen-high', thinking: 'plan it',
      content: 'I will read [server.js](file:///C:/demo/server.js) first.',
      tool_calls: [{ name: 'read_file', args: { Path: 'C:\\demo\\server.js' } }, { name: 'list_dir', args: { DirectoryPath: 'C:\\demo' } }] },
    { step_index: 2, source: 'MODEL', type: 'GENERIC', status: 'DONE', created_at: '2026-12-14T19:05:39Z',
      content: 'Created At: a\nCompleted At: b\nShowing lines 1-2 of 2\n1: const http = 1;' },
    { step_index: 3, source: 'MODEL', type: 'GENERIC', status: 'ERROR', created_at: '2026-12-14T19:05:39Z', error: 'no such dir' },
    { step_index: 4, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:40Z',
      tool_calls: [{ name: 'run_command', args: { CommandLine: 'node --check server.js', toolSummary: 'Syntax check', Cwd: 'C:\\demo' } }, { name: 'run_command', args: { Command: 'echo hi' } }] },
    { step_index: 5, source: 'MODEL', type: 'GENERIC', status: 'DONE', exit_code: 1, created_at: '2026-12-14T19:05:42Z',
      content: 'Created At: a\nCompleted At: b\nCommand exited with code 1.\n\nSyntaxError' },
    { step_index: 6, source: 'MODEL', type: 'GENERIC', status: 'DONE', created_at: '2026-12-14T19:05:42Z', content: 'Command exited with code 0\nhi' },
    { step_index: 7, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:05:43Z',
      tool_calls: [
        { name: 'edit_file', args: { Path: 'C:\\demo\\server.js', Target: 'a', Replacement: 'b' } },
        { name: 'replace_file_content', args: { TargetFile: 'C:\\demo\\x.js', TargetContent: 'c', ReplacementContent: 'd' } },
        { name: 'write_to_file', args: { TargetFile: 'C:\\demo\\new.js', CodeContent: 'new' } },
        { name: 'grep_search', args: { Query: 'http', SearchPath: 'C:\\demo' } },
        { name: 'search_web', args: { query: 'node http' } },
        { name: 'read_url_content', args: { Url: 'https://example.invalid' } },
        { name: 'update_steps', args: { steps: [{ title: 'one', status: 'done' }, { content: 'two', status: 'RUNNING' }, { status: 'todo' }, null] } },
        { name: 'custom_tool', args: { anything: 1 } },
        { name: 'view_file' },
      ] },
    { step_index: 8, source: 'MODEL', type: 'GENERIC', status: 'RUNNING', created_at: '2026-12-14T19:05:48Z' },
    { step_index: 8, source: 'MODEL', type: 'GENERIC', status: 'DONE', created_at: '2026-12-14T19:05:49Z', content: 'edited' },
    { step_index: 9, source: 'SYSTEM', type: 'EPHEMERAL_MESSAGE', status: 'DONE', content: 'reminder' },
    { step_index: 10, source: 'MODEL', type: 'CHECKPOINT', status: 'DONE', content: 'cp' },
    { step_index: 11, source: 'MODEL', type: 'ERROR_MESSAGE', status: 'DONE', created_at: '2026-12-14T19:05:50Z', error: 'rate limited' },
    { step_index: 12, source: 'USER_EXPLICIT', type: 'USER_INPUT', status: 'DONE', created_at: '2026-12-14T19:06:00Z', content: '<USER_SETTINGS_CHANGE>mode</USER_SETTINGS_CHANGE>  plain follow-up  ' },
    { step_index: 13, source: 'MODEL', type: 'GENERIC', status: 'DONE', content: 'orphan result' },
    { step_index: 14, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-14T19:06:01Z', content: 'All good.' },
    { step_index: 'x', type: 'USER_INPUT', content: 'bad index' },
  ]));
  // only the compact log: tool args are JSON strings
  W(logs(c2, 'transcript.jsonl'), jsonl([
    { step_index: 0, source: 'USER_EXPLICIT', type: 'USER_INPUT', status: 'DONE', created_at: '2026-12-15T08:00:00Z', content: '<USER_REQUEST>compact one</USER_REQUEST>' },
    { step_index: 1, source: 'MODEL', type: 'PLANNER_RESPONSE', status: 'DONE', created_at: '2026-12-15T08:00:01Z',
      tool_calls: [{ name: 'run_command', args: { CommandLine: '"cd"', Cwd: '""' } }, { name: 'run_command', args: { CommandLine: '"dir"', Cwd: '"C:\\\\work\\\\compact"', Raw: 'not json', Num: '5' } }] },
  ]));
  // subagent (nesting_depth 1): hidden
  W(logs(c3, 'transcript_full.jsonl'), jsonl([{ step_index: 0, type: 'USER_INPUT', created_at: '2026-12-15T09:00:00Z', content: '<USER_REQUEST>sub</USER_REQUEST>' }]));
  // deleted by `agy conversations clean`: brain folder kept, conversations/<id>.db gone
  W(logs(c4, 'transcript_full.jsonl'), jsonl([{ step_index: 0, type: 'USER_INPUT', created_at: '2026-12-15T10:00:00Z', content: '<USER_REQUEST>cleaned</USER_REQUEST>' }]));
  // cwd only from last_conversations.json; no dates in the steps
  W(logs(c5, 'transcript_full.jsonl'), jsonl([{ step_index: 0, type: 'USER_INPUT', content: 'no wrapper text' }]));
  W(`${A}brain/no-logs/.keep`, '');
  for (const c of [c1, c2, c3, c5]) W(`${A}conversations/${c}.db`, '');
  W(`${A}cache/last_conversations.json`, J({ 'C:\\work\\from-cache': c5, 'C:\\work\\ignored': c1, 'C:\\work\\unknown': 'zzz-not-listed' }));
  let sql = 'CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT, status TEXT, workspace_uris TEXT, nesting_depth INTEGER, last_modified_time TEXT);\n';
  const ins = (vals) => `INSERT INTO conversation_summaries VALUES (${vals.map(q).join(',')});\n`;
  sql += ins([c1, 'Check server.js', 'Read server.js', 'IDLE', J(['file:///C:/demo', 'file:///C:/other']), 0, '2026-12-14 19:10:00.123456Z']);
  sql += ins([c2, '', '', 'IDLE', J(['']), 0, '2026-11-01 10:00:00.5']);
  sql += ins(['other-conv', 'x', '', 'IDLE', J(['file:///C:/work/compact%20uri', 'file://server/share/x']), 0, '2026-11-01 10:00:00']);
  sql += ins([c3, 'Sub', '', 'IDLE', J(['file:///C:/demo']), 1, null]);
  sql += ins([c5, null, null, null, 'not json', null, null]);
  W(`${A}conversation_summaries.db.sql`, sql);
  W('local/agy/bin/agy.exe', '');
}

console.log('wrote', OUT);
