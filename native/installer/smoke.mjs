// Starts a build with the `testing` feature on made-up data and clicks through it; the pictures show whether it works.
//   node installer/smoke.mjs <program> <out folder>       (Mac and Linux)
import { spawn, execSync } from 'node:child_process';
import fs from 'node:fs'; import os from 'node:os'; import path from 'node:path'; import net from 'node:net';
const [bin, out] = process.argv.slice(2).map(p => path.resolve(p));
fs.mkdirSync(out, { recursive: true });
const home = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), 'relay-home-'));
const proj = path.join(home, 'todo-api'), id = 'de300000-0000-4000-8000-000000000001';
fs.mkdirSync(path.join(proj, 'src'), { recursive: true });
fs.writeFileSync(path.join(proj, 'src', 'main.rs'), 'fn main() {\n    println!("hello");\n}\n');
fs.writeFileSync(path.join(proj, 'README.md'), '# Todo API\n\nA small demo.\n');
fs.copyFileSync(new URL('../assets/icon/icon.png', import.meta.url), path.join(proj, 'logo.png'));
fs.copyFileSync(new URL('./smoke.mp4', import.meta.url), path.join(proj, 'clip.mp4'));
const store = path.join(home, '.claude', 'projects', proj.replace(/[^a-zA-Z0-9]/g, '-'));
fs.mkdirSync(store, { recursive: true });
const base = { sessionId: id, cwd: proj, version: '2.1.0', isSidechain: false, userType: 'external' };
const at = n => new Date(Date.now() - 6e5 + n * 1000).toISOString();
const line = (n, type, content, extra = {}) => JSON.stringify({ ...base, type, uuid: `u${n}`, parentUuid: n ? `u${n - 1}` : null, timestamp: at(n), message: { role: type, content, ...(type === 'assistant' ? { model: 'claude-demo', id: `m${n}`, type: 'message', usage: { input_tokens: 10, output_tokens: 20 } } : {}) }, ...extra });
fs.writeFileSync(path.join(store, id + '.jsonl'), [
  line(0, 'user', 'Add due dates to the tasks'),
  line(1, 'assistant', [{ type: 'text', text: `Done. Every task has a **due date** now.\n\n| File | Lines |\n|---|---|\n| \`src/main.rs\` | +3 |\n\n\`\`\`rust\nfn main() {}\n\`\`\`\n\nThe picture is in \`logo.png\`.` }]),
].join('\n') + '\n');
// a stand-in for claude: a box to type in
const cli = path.join(home, '.local', 'bin'); fs.mkdirSync(cli, { recursive: true });
fs.writeFileSync(path.join(cli, 'claude'), `#!${process.execPath}
require('fs').writeFileSync(require('path').join(process.env.HOME,'claude.pid'),String(process.pid));const L='\\u2500'.repeat(80);let b='',said=[];const draw=()=>process.stdout.write('\\x1b[2J\\x1b[HClaude Code (stand-in)\\r\\n'+said.map(s=>'> '+s+'\\r\\n').join('')+L+'\\r\\n\\u276f '+b+'\\r\\n'+L+'\\r\\n  ? for shortcuts\\r\\n\\x1b['+(said.length+3)+';'+(b.length+3)+'H');
process.stdin.setRawMode(true);process.stdin.on('data',d=>{for(const c of d.toString().replace(/\\x1b\\[[0-9;?]*[~a-zA-Z]/g,'')){if(c=='\\r'){said.push(b);b=''}else if(c=='\\x03')process.exit();else if(c=='\\x15')b='';else if(c=='\\x7f')b=b.slice(0,-1);else if(c>=' ')b+=c}draw()});draw();
`, { mode: 0o755 });
for (const f of ['.zprofile', '.zshrc', '.bash_profile', '.bashrc', '.profile']) fs.writeFileSync(path.join(home, f), `export PATH="${cli}:$PATH"\n`);
const env = { ...process.env, HOME: home, RELAY_TEST: '1', RELAY_TEST_PORT: '9351', RELAY_SHUTDOWN_DRY_RUN: '1', RUST_BACKTRACE: '1' };
const log = fs.openSync(path.join(out, 'output.log'), 'w');
const t0 = Date.now();
const app = spawn(bin, [], { env, cwd: home, stdio: ['ignore', log, log] });
let gone = null; app.on('exit', (c, s) => gone = `exited: ${c} ${s ?? ''}`);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const screen = n => { try { execSync(process.platform === 'darwin' ? `screencapture -x "${out}/${n}.png"` : `import -window root "${out}/${n}.png"`, { env: process.env }); } catch (e) { console.log('no screenshot', n); } };
let bad = [];
const ok = (what, yes) => { console.log(yes ? 'ok  ' : 'BAD ', what); if (!yes) bad.push(what); };
const join = async () => { let s; for (let i = 0; i < 60 && !s && !gone; i++) { await sleep(500); s = await new Promise(r => { const s = net.connect(9351, '127.0.0.1', () => r(s)); s.on('error', () => r(null)); }); } return s; };
let c = await join();
ok('starts', !!c); console.log('after', Date.now() - t0, 'ms', gone ?? '');
if (c) {
  let buf = '', wait; const hear = () => { buf = ''; c.on('data', d => { buf += d; let i; while ((i = buf.indexOf('\n')) >= 0) { const l = buf.slice(0, i); buf = buf.slice(i + 1); wait?.(l); } }); c.on('error', () => {}); c.on('close', () => wait?.('closed')); }; hear();
  const run = async a => { if (gone) return gone; const r = new Promise(r => wait = r); c.write(a + '\n'); const o = await Promise.race([r, sleep(15000).then(() => 'no answer')]); if (o !== 'ok') console.log(a, '=>', o); return o; };
  // Linux can't draw into a picture; there it is taken from the screen
  const shot = async n => {
    let made = false;
    if (process.platform === 'darwin') made = await run(`shot ${out}/${n}.png`) === 'ok';
    else try { execSync(`import -window Relay "${out}/${n}.png"`); made = true; } catch {}
    // a window that draws nothing is one colour, and that is a tiny file
    const size = made ? fs.statSync(`${out}/${n}.png`).size : 0;
    ok(`picture ${n} (${size} bytes)`, size > 15000);
  };
  await sleep(2000); const size = await run('size'); console.log(size);
  const [w, h] = size.match(/[\d.]+/g).map(Number); // a small screen makes the window smaller await shot('1-start'); screen('screen-1');
  await run('click 120 158'); await sleep(6000); await shot('2-terminal'); screen('screen-2');
  await run('text hello from the terminal'); await sleep(600); await run('key enter'); await sleep(800); await shot('3-typed');
  await run(`click ${w - 398} 89`); await sleep(1500); await shot('4-chat');
  await run(`click ${w - 500} ${h - 95}`); await run('text hello from the chat'); await sleep(400); await run('key enter'); await sleep(2500); await shot('5-sent');
  await run(`click ${w - 123} 89`); await sleep(2500); await shot('6-code');
  await run('click 398 266'); await sleep(3000); await shot('7-video'); await run(`click ${Math.round(590 + (w - 590) * 0.24)} ${Math.round(h * 0.578)}`); await sleep(2000); await shot('7-video-clicked');
  await run('click 398 322'); await sleep(2000); await shot('7-text');
  await run('click 258 79'); await sleep(2000); await shot('8-settings'); screen('screen-3');
  await run('key escape'); await sleep(500);
  ok('still open', !gone);
  // Relay restarts, what runs in it does not
  const pid = +fs.readFileSync(path.join(home, 'claude.pid'), 'utf8');
  const alive = () => { try { process.kill(pid, 0); return true; } catch { return false; } };
  ok('the agent runs', alive());
  await run('click 120 158'); await run(`click ${w - 398} 89`); await sleep(800); await run(`click ${w - 500} ${h - 95}`); await run('text not sent yet'); await sleep(1500);
  c.write('restart\n');
  for (let i = 0; i < 40 && !gone; i++) await sleep(500);
  ok('closed to restart', !!gone); gone = null;
  c = await join(); ok('open again', !!c);
  if (c) {
    hear(); await sleep(6000); await shot('9-restarted'); await run(`click ${w - 282} 89`); await sleep(2000); await shot('9-terminal');
    ok('the agent ran on', alive() && fs.readFileSync(path.join(home, 'claude.pid'), 'utf8') == pid);
    ok('and Relay has it', fs.readFileSync(path.join(home, '.relay-native', 'logs', 'main.log'), 'utf8').includes('[reopen] ' + id + ' ran on'));
    c.write('quit\n'); await sleep(5000);
    ok('closing stops it', !alive());
  }
}
app.kill('SIGTERM'); await sleep(1500); if (!gone) app.kill('SIGKILL');
const logs = path.join(home, '.relay-native', 'logs'); if (fs.existsSync(logs)) fs.cpSync(logs, path.join(out, 'logs'), { recursive: true });
fs.writeFileSync(path.join(out, 'result.txt'), bad.length ? 'BAD: ' + bad.join(', ') : 'all ok');
process.exit(bad.length ? 1 : 0);
