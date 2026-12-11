// Integration tests: DebugService against a scripted DAP adapter (stdio and TCP) and, when installed, real debugpy.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawnSync, spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { DebugService, registerDebug, connectTcp, freePort } from '../../src/main/debug.mjs';

const FAKE = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'fixtures', 'fake-dap-adapter.mjs');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-dap-'));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };

function harness(opts = {}) {
  const log = [];
  const svc = new DebugService({ emit: (ch, m) => { assert.equal(ch, 'debug:event'); log.push(m); }, timeoutMs: 3000, launchTimeoutMs: 5000, ...opts });
  const until = async (pred, ms = 8000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const hit = log.find(pred); if (hit) return hit; await sleep(20); } throw new Error('timed out; log: ' + JSON.stringify(log.slice(-8))); };
  const ev = (name, session) => (m) => m.kind === 'event' && m.event === name && (session == null || m.session === session);
  const output = () => log.filter(ev('output')).map((m) => m.body.output).join('');
  return { svc, log, until, ev, output };
}
const fake = (extra = {}, args = []) => ({ name: 'Fake', type: 'fake', request: 'launch', program: path.join(tmp, 'prog.txt'), adapter: { command: process.execPath, args: [FAKE, ...args] }, ...extra });

test('stdio adapter: breakpoints after initialized, stack, lazy variables, evaluate, setVariable, step, continue to exit', async () => {
  const { svc, log, until, ev, output } = harness();
  const prog = path.join(tmp, 'prog.txt');
  const info = await svc.start({ config: fake({ program: '${workspaceFolder}/prog.txt' }), folder: tmp, file: prog, breakpoints: { [prog]: [{ line: 3, condition: 'x > 0' }, { line: 9 }] }, functionBreakpoints: [{ name: 'main' }], exceptionFilters: ['uncaught', 'bogus'] });
  assert.equal(info.capabilities.supportsConfigurationDoneRequest, true);
  const bps = await until((m) => m.kind === 'breakpoints');
  assert.deepEqual(bps.breakpoints.map((b) => b.verified), [true, false]);
  await until(ev('stopped'));
  assert.equal(svc.list()[0].state, 'stopped');
  const { threads } = await svc.request(info.id, 'threads');
  const { stackFrames } = await svc.request(info.id, 'stackTrace', { threadId: threads[0].id });
  assert.equal(stackFrames[0].line, 3); assert.equal(stackFrames[0].source.path, prog);
  const { scopes } = await svc.request(info.id, 'scopes', { frameId: stackFrames[0].id });
  const { variables } = await svc.request(info.id, 'variables', { variablesReference: scopes[0].variablesReference });
  assert.deepEqual(variables.map((v) => v.name), ['x', 'obj']);
  assert.equal((await svc.request(info.id, 'variables', { variablesReference: variables[1].variablesReference })).variables[0].name, 'a');
  assert.equal((await svc.request(info.id, 'evaluate', { expression: 'filters', context: 'repl' })).result, '["uncaught"]');
  await assert.rejects(svc.request(info.id, 'evaluate', { expression: 'boom', context: 'watch' }), /NameError \(evaluate\)/);
  assert.equal((await svc.request(info.id, 'setVariable', { variablesReference: 100, name: 'x', value: '41' })).value, '41');
  log.length = 0;
  await svc.request(info.id, 'next', { threadId: 1 });
  await until(ev('stopped'));
  assert.equal((await svc.request(info.id, 'stackTrace', { threadId: 1 })).stackFrames[0].line, 4);
  assert.equal((await svc.request(info.id, 'evaluate', { expression: 'x', context: 'hover' })).result, '42');
  await svc.request(info.id, 'continue', { threadId: 1 });
  await until(ev('exited'));
  await until((m) => m.kind === 'session' && m.info.state === 'ended');
  assert.match(output(), /program finished/);
  assert.equal(svc.list().length, 0);
  assert.equal(log.some(ev('progressStart')), false); // unknown events are not forwarded
});

test('errors: disallowed and unknown requests, timeouts, missing program, failed launch, missing initialized', async () => {
  const { svc } = harness({ timeoutMs: 300, launchTimeoutMs: 600 });
  const info = await svc.start({ config: fake({ stopOnEntry: true }) });
  await assert.rejects(svc.request(info.id, 'launch'), /not allowed/);
  await assert.rejects(svc.request(99, 'threads'), /No debug session 99/);
  await assert.rejects(svc.restart(99), /No debug session 99/);
  await assert.rejects(svc.request(info.id, 'source', { sourceReference: 1 }), /timed out after 300 ms/);
  await assert.rejects(svc.request(info.id, 'modules'), /Unknown request \(modules\)/);
  assert.equal(await svc.stop(info.id), true);
  assert.equal(await svc.stop(info.id), false);
  await assert.rejects(svc.start({ config: { name: 'x' } }), /needs a "type"/);
  await assert.rejects(svc.start({ config: fake({ adapter: { command: 'textmason-no-such-adapter', args: [] } }) }), /not found/);
  await assert.rejects(svc.start({ config: fake({ failLaunch: true }) }), /Launch failed/);
  await assert.rejects(svc.start({ config: fake({ noInitialized: true }) }), /initialize timed out/);
  await assert.rejects(svc.start({ config: { name: 'c', type: 'cobol', request: 'launch' } }), /Unknown debug type/);
  assert.equal(svc.list().length, 0);
});

test('lldb-style fallbacks: the next command is tried when the first is missing', async () => {
  const { svc } = harness();
  const s = await svc.start({ config: fake({ stopOnEntry: true, adapter: undefined, type: 'fake' }), breakpoints: {} }).catch((e) => e);
  assert.match(String(s.message), /Unknown debug type/);
  svc.getSettings = () => ({});
  const spec = { command: 'textmason-missing-1', fallbacks: [process.execPath], args: [FAKE] };
  const sess = { id: 50, cfg: { request: 'launch' }, procs: [], children: new Set(), capabilities: {} };
  await svc.connect(sess, spec);
  assert.equal(sess.procs.length, 1);
  sess.client.close('done'); sess.procs[0].kill();
});

test('runInTerminal (integrated and external fall back to a direct process) and terminal hook; setters during a session', async () => {
  for (const kind of ['integrated', 'external']) {
    const { svc, until, output, ev } = harness();
    const info = await svc.start({ config: fake({ runInTerminal: kind, stopOnEntry: true }) });
    await until(ev('stopped'));
    await until(() => /hello from debuggee/.test(output()));
    assert.match(output(), /runInTerminal: \{"processId":\d+\}/);
    await svc.stop(info.id);
  }
  const calls = [];
  const { svc, until, output, log } = harness({ terminal: { run: async (req) => { calls.push(req); return { processId: 4242 }; } } });
  const info = await svc.start({ config: fake({ runInTerminal: 'integrated', stopOnEntry: true }) });
  await until(() => /4242/.test(output()));
  assert.equal(calls[0].env.FAKE_DAP, '1');
  assert.deepEqual(await svc.setBreakpoints('/p/a.py', [{ line: 2 }]), []);
  assert.ok(log.some((m) => m.kind === 'breakpoints' && m.path === '/p/a.py'));
  await svc.setBreakpoints('/p/a.py', []);
  assert.equal(svc.breakpoints.has('/p/a.py'), false);
  await svc.setFunctionBreakpoints([{ name: 'f', condition: 'a' }]);
  await svc.setExceptionFilters(['raised']);
  assert.equal((await svc.request(info.id, 'evaluate', { expression: 'filters' })).result, '["raised"]');
  await assert.rejects(svc.runInTerminal({}, { args: [] }), /no command/);
  svc.sessions.get(info.id).client.out.destroy(); // a broken session reports errors instead of throwing
  const errs = await svc.setExceptionFilters([]);
  assert.equal(errs.length <= 1, true);
  await svc.stop(info.id);
});

test('TCP server mode: free port, startDebugging child session on the same port, restart, stop kills the tree', async () => {
  const { svc, until, ev, log, output } = harness();
  const info = await svc.start({ config: fake({ startChild: true, stopOnEntry: true, adapter: { command: process.execPath, args: [FAKE, '--server', '${port}'], port: 0 } }) });
  const child = await until((m) => m.kind === 'session' && m.info.parent === info.id && m.info.state === 'running');
  assert.match(output(), /startDebugging: \{\}/);
  assert.match(output(), /listening/);
  const adapterPid = svc.sessions.get(info.id).procs[0].pid;
  await until(ev('stopped', info.id));
  const again = await svc.restart(child.session); // no restart support: stop and start the top-level session again
  assert.notEqual(again.id, info.id);
  await until((m) => m.kind === 'session' && m.session === info.id && m.info.state === 'ended');
  await sleep(300);
  assert.equal(alive(adapterPid), false);
  assert.ok(log.some((m) => m.kind === 'session' && m.session === child.session && m.info.state === 'ended'));
  svc.dispose();
  assert.equal(svc.list().length, 0);
});

test('restart request when supported; connect-only debugServer; connectTcp failure', async () => {
  const { svc, until, ev, log } = harness();
  const info = await svc.start({ config: fake({ stopOnEntry: true }, ['--restart']) });
  await until(ev('stopped'));
  log.length = 0;
  assert.equal((await svc.restart(info.id)).id, info.id);
  await until(ev('exited'));

  const port = await freePort();
  const server = spawn(process.execPath, [FAKE, '--server', String(port)], { stdio: ['ignore', 'pipe', 'inherit'] });
  await new Promise((r) => server.stdout.once('data', r));
  const s2 = await svc.start({ config: { name: 'tcp', type: 'x', request: 'attach', debugServer: port } });
  assert.equal(s2.request, 'attach');
  await svc.stop(s2.id);
  server.kill(); await new Promise((r) => server.once('exit', r));
  await assert.rejects(connectTcp('127.0.0.1', port, 200), /Cannot connect/);
  await assert.rejects(svc.start({ config: { name: 'dead', type: 'x', request: 'attach', debugServer: port } }), /Cannot connect/);
  await assert.rejects(svc.start({ config: fake({ adapter: { command: process.execPath, args: ['-e', 'process.exit(3)'], port: 0 } }) }), /Cannot connect/);
});

test('registerDebug: starts launch.json configurations by name only after trust; validates IPC; disposes on quit and renderer reset', async () => {
  const ws = fs.mkdtempSync(path.join(tmp, 'ws-'));
  fs.mkdirSync(path.join(ws, '.textmason'));
  fs.writeFileSync(path.join(ws, '.textmason', 'launch.json'), `// test\n${JSON.stringify({ configurations: [fake({ name: 'Fake', stopOnEntry: true })] })}`);
  const handlers = new Map(); let quit = null; let reset = null; const events = []; const asked = []; let answer = true;
  const trust = { request: async (dir, reason) => { asked.push([dir, reason]); return answer; } };
  const svc = registerDebug({ handle: (ch, fn) => handlers.set(ch, fn), emit: (_c, m) => events.push(m), getSettings: () => ({}), onQuit: (fn) => { quit = fn; }, onRendererReset: (fn) => { reset = fn; }, trust });
  const call = (ch, ...a) => handlers.get(ch)(...a);
  assert.throws(() => call('debug:start', null), /needs \{ name \} or \{ preset \}/);
  assert.throws(() => call('debug:start', { config: fake() }), /needs \{ name \} or \{ preset \}/); // a raw command line is never accepted
  assert.throws(() => call('debug:start', { name: 'Fake' }), /workspace folder/);
  assert.throws(() => call('debug:request', 'x', 'threads'), /positive integer/);
  assert.throws(() => call('debug:setBreakpoints', '', []), /non-empty/);
  assert.throws(() => call('debug:setBreakpoints', '/a', [{ line: -1 }]), /positive integer/);
  assert.deepEqual(await call('debug:sessions'), []);
  await assert.rejects(call('debug:start', { name: 'Fake', folder: tmp }), /no \.textmason\/launch\.json/);
  await assert.rejects(call('debug:start', { name: 'Nope', folder: ws }), /no configuration named "Nope"/);
  await assert.rejects(call('debug:start', { preset: 'Nope' }), /Unknown debug preset/);

  answer = false;
  await assert.rejects(call('debug:start', { name: 'Fake', folder: ws }), /not trusted/);
  assert.equal(asked[0][0], ws); assert.match(asked[0][1], /Run the debug adapter ".*fake-dap-adapter\.mjs" from \.textmason\/launch\.json/);
  await assert.rejects(call('debug:start', { preset: 'Node.js (js-debug)', folder: ws }), /not trusted/); // uses ${workspaceFolder}
  assert.equal(svc.list().length, 0);
  answer = true;

  const info = await call('debug:start', { name: 'Fake', folder: ws, file: 7, breakpoints: { '/a.py': [{ line: 1 }] }, functionBreakpoints: [{ name: 'f' }, { nope: 1 }], exceptionFilters: ['raised', 3] });
  assert.deepEqual(svc.functionBreakpoints, [{ name: 'f' }]); assert.deepEqual(svc.exceptionFilters, ['raised']);
  await call('debug:request', info.id, 'threads', null);
  await call('debug:setBreakpoints', '/a.py', [{ line: 2 }]);
  await call('debug:setFunctionBreakpoints', 'bad');
  await call('debug:setExceptionFilters', null);
  const pid = svc.sessions.get(info.id).procs[0].pid;
  const r = await call('debug:restart', info.id);
  await call('debug:stop', r.id);
  const s2 = await call('debug:start', { name: 'Fake', folder: ws });
  const pid2 = svc.sessions.get(s2.id).procs[0].pid;
  reset(); // renderer crashed or reloaded
  assert.equal(svc.list().length, 0);
  const s3 = await call('debug:start', { name: 'Fake', folder: ws });
  const pid3 = svc.sessions.get(s3.id).procs[0].pid;
  quit();
  await sleep(300);
  assert.equal(alive(pid), false); assert.equal(alive(pid2), false); assert.equal(alive(pid3), false);
  assert.ok(events.length > 0);
});

test('output is batched per session and category; the default trust is the app-wide service', async () => {
  const { svc, log } = harness();
  const s = { id: 77 };
  svc.output(s, 'a', 'stdout'); svc.output(s, 'b\n', 'stdout'); svc.output(s, 'err', 'stderr');
  svc.output(s, 'x'.repeat(70 * 1024), 'stdout');
  await sleep(40);
  assert.deepEqual(log.map((m) => [m.body.category, m.body.output.length]), [['stdout', 3], ['stderr', 3], ['stdout', 70 * 1024]]);
  await assert.rejects(new DebugService({ emit: () => {} }).trust.request(tmp, 'x'), /not initialised/);
});

const hasDebugpy = spawnSync('python3', ['-c', 'import debugpy'], { stdio: 'ignore' }).status === 0;
test('real debugpy: breakpoint hit, variables, step over, evaluate, continue to exit', { skip: !hasDebugpy && 'debugpy is not installed (pip install debugpy)', timeout: 60000 }, async () => {
  const script = path.join(tmp, 'demo.py');
  fs.writeFileSync(script, 'def add(a, b):\n    total = a + b\n    return total\n\nx = 10\ny = add(x, 5)\nprint("result", y)\n');
  const { svc, until, ev, log, output } = harness({ timeoutMs: 15000, launchTimeoutMs: 30000 });
  const info = await svc.start({ config: { name: 'Python', type: 'python', request: 'launch', program: '${file}', cwd: '${fileDirname}', console: 'integratedTerminal', justMyCode: true }, folder: tmp, file: script, breakpoints: { [script]: [{ line: 6 }] } }); // integratedTerminal exercises runInTerminal
  const stopped = await until(ev('stopped'), 30000);
  const threadId = stopped.body.threadId;
  let frames = (await svc.request(info.id, 'stackTrace', { threadId })).stackFrames;
  assert.equal(frames[0].line, 6);
  const { scopes } = await svc.request(info.id, 'scopes', { frameId: frames[0].id });
  const vars = (await svc.request(info.id, 'variables', { variablesReference: scopes[0].variablesReference })).variables;
  assert.equal(vars.find((v) => v.name === 'x').value, '10');
  log.length = 0;
  await svc.request(info.id, 'next', { threadId });
  await until(ev('stopped'), 15000);
  frames = (await svc.request(info.id, 'stackTrace', { threadId })).stackFrames;
  assert.equal(frames[0].line, 7);
  assert.equal((await svc.request(info.id, 'evaluate', { expression: 'y * 2', frameId: frames[0].id, context: 'repl' })).result, '30');
  await svc.request(info.id, 'continue', { threadId });
  await until(ev('terminated'), 20000);
  await until(() => /result 15/.test(output()), 5000);
  await until((m) => m.kind === 'session' && m.info.state === 'ended', 5000);

  // the built-in preset for the open file needs no trust: nothing in it comes from the folder
  log.length = 0; svc.trust = { request: async () => { throw new Error('trust must not be asked'); } };
  svc.breakpoints.clear();
  await svc.startPreset({ preset: 'Python (debugpy)', folder: tmp, file: script });
  await until(() => /result 15/.test(output()), 20000);
  await until((m) => m.kind === 'session' && m.info.state === 'ended', 10000);
});

test.after(() => { fs.rmSync(tmp, { recursive: true, force: true }); });
