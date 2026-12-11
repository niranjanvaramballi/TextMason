// Integrated terminal backend (FR-X04): node-pty service, shell detection, process-tree kill, fallback.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { EventEmitter } from 'node:events';
import { PtyService, loadNodePty, ensureExecutable, detectShells, buildEnv, resolveCwd, descendants, killProcessTree, processCwd } from '../../src/main/pty.mjs';
import { findTermLinks, resolveTermPath, osc7Path } from '../../src/core/termlinks.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-pty-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
async function until(fn, ms = 5000) { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (fn()) return true; await sleep(20); } return false; }

function realService(settings = {}) {
  const events = [];
  const svc = new PtyService({ emit: (ch, p) => events.push([ch, p]), getSettings: () => ({ 'terminal.shell': '/bin/bash', 'terminal.shellArgs': ['--norc', '--noprofile'], ...settings }), env: { ...process.env, PS1: '$ ' } });
  const out = (id) => events.filter(([c, p]) => c === 'pty:data' && p.id === id).map(([, p]) => p.data).join('');
  const exit = (id) => events.find(([c, p]) => c === 'pty:exit' && p.id === id)?.[1];
  return { svc, events, out, exit };
}

test('node-pty loads and spawns a real PTY: echo, exit code, TERM', async () => {
  const { svc, out, exit } = realService({ 'terminal.env': { TM_TEST: 'yes' } });
  assert.equal(svc.available, true);
  const t = svc.create({ cwd: tmp, cols: 100, rows: 30 });
  assert.equal(t.cwd, tmp); assert.equal(t.shellId, 'custom'); assert.equal(t.shell, 'bash');
  svc.write(t.id, 'echo "[$TERM $TM_TEST $(pwd)]"; exit 7\r');
  assert.ok(await until(() => exit(t.id)));
  assert.match(out(t.id), new RegExp(`\\[xterm-256color yes ${tmp}\\]`));
  assert.deepEqual(exit(t.id), { id: t.id, code: 7, signal: 0 });
  assert.equal(svc.write(t.id, 'x'), false); assert.equal(svc.resize(t.id, 10, 10), false); assert.equal(svc.kill(t.id), false); assert.equal(svc.ack(t.id, 1), false);
});

test('interactive input and resize reach the program through the PTY', async () => {
  const { svc, out, exit } = realService();
  const t = svc.create({ folder: tmp });
  svc.write(t.id, 'read x; echo got:$x\r'); await sleep(200); svc.write(t.id, 'hello\r');
  assert.ok(await until(() => out(t.id).includes('got:hello')));
  assert.equal(svc.resize(t.id, 120, 40), true);
  svc.write(t.id, 'stty size\r');
  assert.ok(await until(() => out(t.id).includes('40 120')));
  svc.write(t.id, 'exit\r'); assert.ok(await until(() => exit(t.id)));
});

test('kill takes down the shell and every process it started', async () => {
  const { svc, out, exit } = realService();
  const t = svc.create({});
  svc.write(t.id, 'sleep 1001 & echo bg:$!; sleep 1002\r');
  assert.ok(await until(() => /bg:\d+/.test(out(t.id))));
  await sleep(200);
  const bg = +out(t.id).match(/bg:(\d+)/)[1];
  const fg = descendants(t.pid, (await import('node:child_process')).execFileSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' })).filter((p) => p !== bg);
  assert.ok(fg.length >= 1 && alive(bg));
  assert.equal(svc.kill(t.id), true);
  assert.ok(await until(() => exit(t.id)));
  assert.ok(await until(() => !alive(bg) && fg.every((p) => !alive(p)) && !alive(t.pid)));
});

test('dispose force-kills all terminals', async () => {
  const { svc, exit } = realService();
  const a = svc.create({}); const b = svc.create({});
  svc.dispose();
  assert.ok(await until(() => exit(a.id) && exit(b.id)));
  assert.equal(exit(a.id).signal, 9);
});

test('argument validation', () => {
  const { svc } = realService();
  assert.throws(() => svc.create(null), /object/); assert.throws(() => svc.create([]), /object/);
  assert.throws(() => svc.create({ shellId: 'nope' }), /unknown shell/);
  assert.throws(() => svc.create({ shellId: 5 }), /string/);
  assert.throws(() => svc.create({ cols: 0 }), /cols/); assert.throws(() => svc.create({ rows: 1.5 }), /rows/);
  assert.throws(() => svc.create({ cwd: {} }), /cwd/);
  assert.throws(() => svc.write(1, 42), /string/); assert.throws(() => svc.write(1, 'x'.repeat((1 << 20) + 1)), /1 MB/);
  assert.throws(() => svc.resize(1, 'a', 2), /cols/); assert.throws(() => svc.resize(1, 2, 5000), /rows/);
  const t = svc.create({}); assert.throws(() => svc.ack(t.id, -1), /chars/); svc.kill(t.id, { force: true });
});

test('fallback: a loader that throws leaves the service unavailable with a one-line reason', () => {
  const svc = new PtyService({ emit() {}, getSettings: () => ({}), loader: () => { throw new Error('NODE_MODULE_VERSION mismatch\nstack'); } });
  assert.equal(svc.available, false);
  assert.equal(svc.info().error, 'NODE_MODULE_VERSION mismatch'); assert.equal(svc.info().available, false);
  assert.throws(() => svc.create({}), /unavailable: NODE_MODULE_VERSION/);
  assert.equal(new PtyService({ emit() {}, getSettings: () => ({}), loader: () => { throw 'plain'; } }).error, 'plain');
});

class FakeProc extends EventEmitter {
  constructor() { super(); this.pid = 4242; this.log = []; }
  onData(fn) { this.on('data', fn); } onExit(fn) { this.on('exit', fn); }
  write(d) { this.log.push(['write', d]); } resize(c, r) { this.log.push(['resize', c, r]); }
  pause() { this.log.push(['pause']); } resume() { this.log.push(['resume']); } kill() { this.log.push(['kill']); throw new Error('gone'); }
}

test('output is batched, flow-controlled by acks, and flushed before exit', async () => {
  const procs = []; const events = []; const kills = [];
  const fake = { spawn: (file, args, opts) => { const p = new FakeProc(); p.file = file; p.args = args; p.opts = opts; procs.push(p); return p; } };
  const svc = new PtyService({ emit: (c, p) => events.push([c, p]), getSettings: () => ({ 'terminal.shellArgs': ['-x'], 'terminal.cwd': 'sub' }), loader: () => fake, platform: 'linux', env: { SHELL: '/bin/sh' },
    shells: () => [{ id: 'sh', name: 'sh', path: '/bin/sh', args: [] }], killer: (pid, o) => { kills.push([pid, o.force]); o.done(); }, batchMs: 20, maxBatch: 10, highWater: 15, lowWater: 5 });
  fs.mkdirSync(path.join(tmp, 'sub'), { recursive: true });
  const t = svc.create({ folder: tmp });
  const p = procs[0];
  assert.deepEqual(p.args, ['-x']); assert.equal(p.opts.cwd, path.join(tmp, 'sub')); assert.equal(p.opts.useConptyDll, false);
  p.emit('data', 'abc'); p.emit('data', 'def');
  assert.equal(events.length, 0); await sleep(40);
  assert.deepEqual(events.shift(), ['pty:data', { id: t.id, data: 'abcdef' }]);
  p.emit('data', '0123456789AB'); // over maxBatch: immediate flush; over highWater: paused
  assert.deepEqual(events.shift(), ['pty:data', { id: t.id, data: '0123456789AB' }]);
  assert.deepEqual(p.log.at(-1), ['pause']);
  svc.ack(t.id, 6); assert.deepEqual(p.log.at(-1), ['pause']);
  svc.ack(t.id, 100); assert.deepEqual(p.log.at(-1), ['resume']);
  p.emit('data', 'tail'); p.emit('exit', { exitCode: 0 });
  assert.deepEqual(events, [['pty:data', { id: t.id, data: 'tail' }], ['pty:exit', { id: t.id, code: 0, signal: 0 }]]);
  const t2 = svc.create({}); svc.write(t2.id, 'ls\r'); svc.resize(t2.id, 90, 20);
  assert.equal(svc.kill(t2.id), true); assert.deepEqual(kills, [[4242, false]]);
  assert.deepEqual(procs[1].log, [['write', 'ls\r'], ['resize', 90, 20], ['kill']]);
});

test('Windows: conpty.dll first, plain ConPTY if that spawn fails; other platforms rethrow', () => {
  let n = 0; const seen = [];
  const fake = { spawn: (f, a, o) => { seen.push(o.useConptyDll); if (n++ === 0) throw new Error('Cannot find conpty.dll'); return new FakeProc(); } };
  const mk = (platform) => new PtyService({ emit() {}, getSettings: () => ({}), loader: () => fake, platform, env: {}, shells: () => [{ id: 'cmd', name: 'cmd', path: 'cmd.exe', args: [] }] });
  mk('win32').create({}); assert.deepEqual(seen, [true, undefined]);
  n = 0; assert.throws(() => mk('darwin').create({}), /conpty/);
});

test('shells(): terminal.shell overrides the default, shellArgs apply only when valid', () => {
  const svc = (s) => new PtyService({ emit() {}, getSettings: () => s, loader: () => ({}), platform: 'linux', env: {}, shells: () => [{ id: 'bash', name: 'bash', path: '/bin/bash', args: [] }] });
  assert.deepEqual(svc({ 'terminal.shell': ' C:\\x\\nu.exe ', 'terminal.shellArgs': [] }).shells()[0], { id: 'custom', name: 'nu', path: 'C:\\x\\nu.exe', args: [] });
  assert.deepEqual(svc({ 'terminal.shellArgs': ['-l', 3] }).shells()[0].args, []);
  assert.deepEqual(svc({ 'terminal.shell': 5, 'terminal.shellArgs': ['-l'] }).info().shells, [{ id: 'bash', name: 'bash', path: '/bin/bash' }]);
  assert.deepEqual(new PtyService({ emit() {}, getSettings: () => ({ 'terminal.shellArgs': ['-l'] }), loader: () => ({}), shells: () => [] }).shells(), []);
});

test('detectShells on Windows: pwsh, Windows PowerShell, cmd, Git Bash', () => {
  const have = new Set(['C:\\Tools\\pwsh.exe', 'C:\\Program Files\\Git\\bin\\bash.exe']);
  const list = detectShells({ platform: 'win32', env: { Path: 'C:\\Tools;', SystemRoot: 'C:\\Windows', ProgramFiles: 'C:\\Program Files', ComSpec: 'C:\\Windows\\system32\\cmd.exe' }, exists: (p) => have.has(p) });
  assert.deepEqual(list.map((s) => [s.id, s.path]), [['pwsh', 'C:\\Tools\\pwsh.exe'], ['powershell', 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe'], ['cmd', 'C:\\Windows\\system32\\cmd.exe'], ['gitbash', 'C:\\Program Files\\Git\\bin\\bash.exe']]);
  assert.deepEqual(list[3].args, ['--login', '-i']);
  const pf = detectShells({ platform: 'win32', env: { PATH: '', ProgramFiles: 'D:\\PF', LOCALAPPDATA: 'C:\\U\\AppData\\Local' }, exists: (p) => p === 'D:\\PF\\PowerShell\\7\\pwsh.exe' || p === 'C:\\U\\AppData\\Local\\Programs\\Git\\bin\\bash.exe' });
  assert.deepEqual(pf.map((s) => s.path), ['D:\\PF\\PowerShell\\7\\pwsh.exe', 'C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe', 'C:\\Windows\\System32\\cmd.exe', 'C:\\U\\AppData\\Local\\Programs\\Git\\bin\\bash.exe']);
  assert.deepEqual(detectShells({ platform: 'win32', env: { windir: 'E:\\W' }, exists: () => false }).map((s) => s.id), ['powershell', 'cmd']);
});

test('detectShells on macOS and Linux: $SHELL first, then /etc/shells entries that exist', () => {
  const etc = '# comment\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/usr/sbin/nologin\n/bin/false\n/bin/missing\n';
  const mac = detectShells({ platform: 'darwin', env: {}, exists: (p) => p !== '/bin/missing', readFile: () => etc });
  assert.deepEqual(mac.map((s) => s.path), ['/bin/zsh', '/bin/sh', '/bin/bash']); assert.deepEqual(mac[0].args, ['-l']);
  const lin = detectShells({ platform: 'linux', env: { SHELL: '/usr/bin/fish' }, exists: () => true, readFile: () => { throw new Error('ENOENT'); } });
  assert.deepEqual(lin, [{ id: 'fish', name: 'fish', path: '/usr/bin/fish', args: [] }]);
  assert.equal(detectShells({ platform: 'linux', env: {}, readFile: () => '' })[0].path, '/bin/bash');
  assert.ok(detectShells().length >= 1);
});

test('buildEnv strips Electron switches, applies terminal.env, sets TERM on POSIX', () => {
  const e = buildEnv({ ELECTRON_RUN_AS_NODE: '1', ELECTRON_NO_ATTACH_CONSOLE: '1', DROP: 'x', KEEP: 'y' }, { DROP: null, ADD: 'z', BAD: 3 }, 'linux');
  assert.deepEqual(e, { KEEP: 'y', ADD: 'z', TERM_PROGRAM: 'TextMason', COLORTERM: 'truecolor', TERM: 'xterm-256color', LANG: 'en_US.UTF-8' });
  assert.deepEqual(buildEnv({ LANG: 'de_DE.UTF-8' }, 'junk', 'darwin').LANG, 'de_DE.UTF-8');
  assert.equal(buildEnv({}, null, 'win32').TERM, undefined);
});

test('resolveCwd precedence: explicit, terminal.cwd (absolute or relative), folder, home', () => {
  assert.equal(resolveCwd({ cwd: tmp, folder: '/', setting: '/' }), tmp);
  assert.equal(resolveCwd({ folder: tmp, setting: os.tmpdir() }), os.tmpdir());
  assert.equal(resolveCwd({ folder: tmp, setting: 'sub' }), path.join(tmp, 'sub'));
  assert.equal(resolveCwd({ setting: 'sub', home: '/h' }), '/h');
  assert.equal(resolveCwd({ cwd: '/does/not/exist', folder: tmp }), tmp);
  assert.equal(resolveCwd({}), os.homedir());
});

test('killProcessTree: Windows uses taskkill /T /F; POSIX signals descendants, escalates, survives missing ps', async () => {
  const calls = []; let done = 0;
  const child = new EventEmitter();
  killProcessTree(77, { platform: 'win32', run: (c, a) => { calls.push([c, ...a]); return child; }, done: () => done++ });
  assert.deepEqual(calls, [['taskkill', '/pid', '77', '/T', '/F']]);
  child.emit('exit'); child.emit('error', new Error('x')); assert.equal(done, 2);
  const sent = [];
  killProcessTree(10, { platform: 'linux', force: true, ps: () => '10 1\n11 10\n12 11\n 13  99\n', signal: (p, s) => { sent.push([p, s]); if (p === 12) throw new Error('ESRCH'); } });
  assert.deepEqual(sent, [[10, 'SIGKILL'], [11, 'SIGKILL'], [12, 'SIGKILL']]);
  sent.length = 0;
  killProcessTree(10, { platform: 'linux', ps: () => { throw new Error('no ps'); }, signal: (p, s) => sent.push([p, s]) });
  assert.deepEqual(sent, [[10, 'SIGHUP']]);
  await sleep(1600); assert.deepEqual(sent, [[10, 'SIGHUP'], [10, 'SIGKILL']]);
  assert.deepEqual(descendants(1, '\n2 1\nbad\n3 2\n4 1\n'), [2, 4, 3]);
});

test('loadNodePty resolves the module and ensureExecutable fixes spawn-helper modes', () => {
  assert.equal(typeof loadNodePty().spawn, 'function');
  assert.equal(typeof loadNodePty('darwin').spawn, 'function');
  const f = path.join(tmp, 'helper'); fs.writeFileSync(f, ''); fs.chmodSync(f, 0o644);
  assert.equal(ensureExecutable(f), true); assert.ok(fs.statSync(f).mode & 0o100);
  assert.equal(ensureExecutable(f), true); assert.equal(ensureExecutable(path.join(tmp, 'none')), false);
});

test('terminal links: path:line:col, path(line,col), Python tracebacks; URLs and times ignored', () => {
  const l = findTermLinks('src/a.js:12:5 x  C:\\p\\b.cs(3,7): error  File "/x/y.py", line 9  https://h.io:8080/z 12:30:45 Makefile:3 note:4');
  assert.deepEqual(l.map((x) => [x.file, x.line, x.column]), [['src/a.js', 12, 5], ['C:\\p\\b.cs', 3, 7], ['/x/y.py', 9, 1]]);
  assert.deepEqual(findTermLinks('  at f (./lib/m.mjs:4)').map((x) => [x.start, x.end, x.text]), [[8, 21, './lib/m.mjs:4']]);
  assert.deepEqual(findTermLinks('File "a/b.py", line 2 b.py:3'), [{ start: 0, end: 21, text: 'File "a/b.py", line 2', file: 'a/b.py', line: 2, column: 1 }, { start: 22, end: 28, text: 'b.py:3', file: 'b.py', line: 3, column: 1 }]);
  assert.deepEqual(findTermLinks('main.c(10)').map((x) => x.line), [10]);
  assert.deepEqual(findTermLinks('File "q.py", line 5').length, 1);
});

test('resolveTermPath joins relative paths to the terminal folder', () => {
  assert.equal(resolveTermPath('src/a.js', { cwd: '/w/', windows: false }), '/w/src/a.js');
  assert.equal(resolveTermPath('./a.js', { cwd: 'C:\\w', windows: true }), 'C:\\w\\a.js');
  assert.equal(resolveTermPath('/abs/a', { cwd: '/w', windows: false }), '/abs/a');
  assert.equal(resolveTermPath('D:/x.c', { windows: true }), 'D:/x.c');
  assert.equal(resolveTermPath('\\\\srv\\x.c', { windows: true }), '\\\\srv\\x.c');
  assert.equal(resolveTermPath('~/n.txt', { home: '/home/u', windows: false }), '/home/u/n.txt');
  assert.equal(resolveTermPath('~/n.txt', { windows: false }), null);
  assert.equal(resolveTermPath('a.js', { windows: false }), null);
});

test('Basic (fallback) terminal honours terminal.shell', async () => {
  const { TerminalService } = await import('../../src/main/processes.mjs');
  assert.equal(new TerminalService(() => {}, () => ({ 'terminal.shell': '/bin/sh' })).defaultShell(), '/bin/sh');
});

test('cwd follows the shell after cd; falls back to the start folder', async () => {
  const { svc, out, exit } = realService();
  const t = svc.create({ cwd: tmp });
  assert.equal(await svc.cwd(t.id), tmp);
  svc.write(t.id, `cd ${os.tmpdir()}; echo moved\r`); assert.ok(await until(() => out(t.id).includes('moved\r')));
  assert.equal(await svc.cwd(t.id), fs.realpathSync(os.tmpdir()));
  svc.write(t.id, 'exit\r'); assert.ok(await until(() => exit(t.id)));
  assert.equal(await svc.cwd(t.id), null);
  const fake = new PtyService({ emit() {}, getSettings: () => ({}), loader: () => ({ spawn: () => new FakeProc() }), platform: 'win32', env: {}, shells: () => [{ id: 'cmd', name: 'cmd', path: 'cmd.exe', args: [] }] });
  const w = fake.create({ cwd: tmp }); assert.equal(await fake.cwd(w.id), tmp);
});

test('processCwd: /proc on Linux, lsof on macOS, nothing elsewhere', async () => {
  assert.equal(await processCwd(1, { platform: 'linux', readlink: async () => '/w' }), '/w');
  assert.equal(await processCwd(1, { platform: 'linux', readlink: async () => { throw new Error('EACCES'); } }), null);
  assert.equal(await processCwd(1, { platform: 'win32' }), null);
  const lsof = (out, err = null) => (cmd, args, opts, cb) => cb(err, out);
  assert.equal(await processCwd(5, { platform: 'darwin', run: lsof('p5\nfcwd\nn/Users/me/x\n') }), '/Users/me/x');
  assert.equal(await processCwd(5, { platform: 'darwin', run: lsof('p5\n') }), null);
  assert.equal(await processCwd(5, { platform: 'darwin', run: lsof('', new Error('no lsof')) }), null);
});

test('osc7Path decodes shell-announced folders', () => {
  assert.equal(osc7Path('file://host/home/u/my%20dir'), '/home/u/my dir');
  assert.equal(osc7Path('file:///C:/work'), 'C:/work');
  assert.equal(osc7Path('file://h/%E0%A4%A'), null);
  assert.equal(osc7Path('http://x/y'), null);
});

test('watchOwner: renderer crash or main-frame reload kills all PTYs; sub-frames, in-page and other pages do not', () => {
  const procs = [];
  const mk = () => new PtyService({ emit() {}, getSettings: () => ({}), loader: () => ({ spawn: () => { const p = new FakeProc(); procs.push(p); return p; } }), platform: 'linux', env: {}, shells: () => [{ id: 'sh', name: 'sh', path: '/bin/sh', args: [] }], killer: (pid, o) => { killed.push(o.force); } });
  const killed = []; const svc = mk(); let owner = true; let also = 0;
  const wc = new EventEmitter(); svc.watchOwner(wc, () => owner, () => also++);
  svc.create({}); svc.create({});
  wc.emit('did-start-navigation', { isMainFrame: false, isSameDocument: false });
  wc.emit('did-start-navigation', { isMainFrame: true, isSameDocument: true });
  wc.emit('did-start-navigation', {}, 'x', true, true);
  assert.deepEqual(killed, []);
  owner = false; wc.emit('render-process-gone'); assert.deepEqual(killed, []);
  owner = true; wc.emit('did-start-navigation', { isMainFrame: true, isSameDocument: false });
  assert.deepEqual(killed, [true, true]); assert.equal(also, 1);
  wc.emit('did-start-navigation', {}, 'x', false, true); wc.emit('render-process-gone');
  assert.equal(also, 3);
  const def = new PtyService({ emit() {}, getSettings: () => ({}), loader: () => ({}) }); const wc2 = new EventEmitter();
  def.watchOwner(wc2, () => true); wc2.emit('render-process-gone');
});
