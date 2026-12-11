// Unit tests: DAP framing, ${variable} substitution, launch.json parsing, adapter presets, DapClient basics.
import test from 'node:test';
import assert from 'node:assert/strict';
import { PassThrough } from 'node:stream';
import { encodeMessage, MessageReader, MAX_HEADER, MAX_MESSAGE, substituteVariables, parseLaunchJson, LAUNCH_TEMPLATES, launchFileText, adapterFor, launchArguments, formatError } from '../src/core/dapProtocol.mjs';
import { DapClient, breakpointList, externalTerminalCandidates } from '../src/main/debug.mjs';

const bytes = (s) => new TextEncoder().encode(s);

test('DAP framing: Content-Length counts bytes; split chunks and several messages per chunk', () => {
  const a = encodeMessage({ seq: 1, type: 'event', event: 'output', body: { output: 'héllo ✓' } });
  const b = encodeMessage({ seq: 2, type: 'response', success: true });
  const head = new TextDecoder().decode(a).split('\r\n\r\n')[0];
  assert.equal(head, `Content-Length: ${new TextEncoder().encode(JSON.stringify({ seq: 1, type: 'event', event: 'output', body: { output: 'héllo ✓' } })).length}`);
  const r = new MessageReader();
  const all = new Uint8Array([...a, ...b]);
  const out = [];
  for (let i = 0; i < all.length; i += 7) out.push(...r.push(all.subarray(i, i + 7))); // splits inside headers and multi-byte characters
  assert.deepEqual(out.map((m) => m.seq), [1, 2]);
  assert.equal(out[0].body.output, 'héllo ✓');
  assert.deepEqual(r.push(new Uint8Array([...a, ...b])).map((m) => m.seq), [1, 2]);
  const big = encodeMessage({ seq: 3, body: 'x'.repeat(200000) }); const r2 = new MessageReader(); const got = [];
  for (let i = 0; i < big.length; i += 1000) got.push(...r2.push(big.subarray(i, i + 1000)));
  assert.equal(got[0].body.length, 200000);
});

test('DAP framing: headers without Content-Length and invalid JSON are reported and skipped', () => {
  const errors = [];
  const r = new MessageReader((e) => errors.push(e.message));
  const out = r.push(new Uint8Array([...bytes('X-Other: 1\r\n\r\n'), ...bytes('Content-Length: 3\r\ncontent-type: x\r\n\r\n{x}'), ...encodeMessage({ seq: 9 })]));
  assert.deepEqual(out, [{ seq: 9 }]);
  assert.equal(errors.length, 2); assert.match(errors[0], /without Content-Length/); assert.match(errors[1], /Invalid DAP message/);
  assert.deepEqual(new MessageReader().push(bytes('Content-Length: 10\r\n\r\n{"a"')), []); // incomplete body waits
  assert.deepEqual(new MessageReader().push(bytes('X: 1\r\n\r\n')), []);
});

test('substituteVariables: file, folder, env (case-insensitive), nested values, unknown kept', () => {
  const ctx = { file: '/w/src/app.test.py', workspaceFolder: '/w', env: { HOME: '/home/u', Path: 'C:\\bin' } };
  const r = substituteVariables({ program: '${file}', cwd: '${fileDirname}', args: ['${fileBasenameNoExtension}', '${fileBasename}', '${fileExtname}', '${relativeFile}'], env: { H: '${env:HOME}', P: '${env:PATH}', N: '${env:NOPE}' }, keep: '${port}', ws: '${workspaceFolderBasename}${pathSeparator}', n: 3, b: true, z: null }, ctx);
  assert.deepEqual(r, { program: '/w/src/app.test.py', cwd: '/w/src', args: ['app.test', 'app.test.py', '.py', 'src/app.test.py'], env: { H: '/home/u', P: 'C:\\bin', N: '' }, keep: '${port}', ws: 'w/', n: 3, b: true, z: null });
  const w = substituteVariables(['${fileDirname}', '${fileBasenameNoExtension}', '${relativeFile}', '${pathSeparator}', '${fileExtname}'], { file: 'C:\\p\\Makefile', workspaceFolder: 'D:\\other' });
  assert.deepEqual(w, ['C:\\p', 'Makefile', 'C:\\p\\Makefile', '\\', '']);
  assert.deepEqual(substituteVariables('${file}|${fileDirname}|${workspaceFolder}'), '||');
  assert.equal(substituteVariables('${fileDirname}', { file: 'plain.py' }), '');
});

test('parseLaunchJson: comments, trailing commas, validation errors', () => {
  const list = parseLaunchJson('// hi\n{ "configurations": [ { "name": "a", "type": "python", "request": "launch", }, ], }');
  assert.equal(list[0].name, 'a');
  assert.throws(() => parseLaunchJson('{ nope'), /launch\.json/);
  assert.throws(() => parseLaunchJson('{"configurations": {}}'), /"configurations" array/);
  assert.throws(() => parseLaunchJson('null'), /"configurations" array/);
  assert.throws(() => parseLaunchJson('{"configurations": [{"name": "a", "type": "x", "request": "run"}]}'), /configuration 1/);
  assert.throws(() => parseLaunchJson('{"configurations": [null]}'), /configuration 1/);
  const text = launchFileText(LAUNCH_TEMPLATES.map((t) => t.config));
  assert.equal(parseLaunchJson(text).length, LAUNCH_TEMPLATES.length);
  assert.match(text, /\$\{env:NAME\}/);
});

test('adapterFor: every preset and custom adapters', () => {
  const win = { platform: 'win32' };
  assert.deepEqual(adapterFor({ type: 'python' }, win), { command: 'py', args: ['-m', 'debugpy.adapter'] });
  assert.deepEqual(adapterFor({ type: 'debugpy' }, { platform: 'linux' }), { command: 'python3', args: ['-m', 'debugpy.adapter'] });
  assert.equal(adapterFor({ type: 'python' }, { settings: { 'debug.pythonPath': '/venv/bin/python' } }).command, '/venv/bin/python');
  assert.equal(adapterFor({ type: 'python' }).command, 'python3');
  assert.throws(() => adapterFor({ type: 'pwa-node' }), /debug\.jsDebugPath/);
  assert.deepEqual(adapterFor({ type: 'node' }, { settings: { 'debug.jsDebugPath': 'C:\\js-debug\\' } }), { command: 'node', args: ['C:\\js-debug/src/dapDebugServer.js', '${port}', '127.0.0.1'], port: 0 });
  assert.deepEqual(adapterFor({ type: 'go' }), { command: 'dlv', args: ['dap', '--listen', '127.0.0.1:${port}'], port: 0 });
  assert.deepEqual(adapterFor({ type: 'lldb-dap' }), { command: 'lldb-dap', fallbacks: ['lldb-vscode'], args: [] });
  assert.deepEqual(adapterFor({ type: 'lldb' }, { settings: { 'debug.lldbDapPath': '/opt/lldb-dap' } }), { command: '/opt/lldb-dap', args: [] });
  assert.deepEqual(adapterFor({ type: 'gdb' }), { command: 'gdb', args: ['-i', 'dap'] });
  assert.deepEqual(adapterFor({ type: 'coreclr' }), { command: 'netcoredbg', args: ['--interpreter=vscode'] });
  assert.equal(adapterFor({ type: 'netcoredbg' }, { settings: { 'debug.netcoredbgPath': 'n.exe' } }).command, 'n.exe');
  assert.throws(() => adapterFor({ type: 'java' }), /debug\.javaDebugPort/);
  assert.deepEqual(adapterFor({ type: 'java' }, { settings: { 'debug.javaDebugPort': 5005 } }), { host: '127.0.0.1', port: 5005 });
  assert.deepEqual(adapterFor({ type: 'java', debugPort: '6000' }), { host: '127.0.0.1', port: 6000 });
  assert.deepEqual(adapterFor({ type: 'x', debugServer: '4711' }), { host: '127.0.0.1', port: 4711 });
  assert.deepEqual(adapterFor({ type: 'x', adapter: { command: 'a', cwd: '/c', env: { A: '1' } } }), { command: 'a', args: [], cwd: '/c', env: { A: '1' } });
  assert.deepEqual(adapterFor({ type: 'x', adapter: { command: 'a', args: ['--port', '${port}'], port: 0 } }), { command: 'a', args: ['--port', '${port}'], cwd: undefined, env: undefined, port: 0, host: '127.0.0.1' });
  assert.deepEqual(adapterFor({ type: 'x', adapter: { host: '10.0.0.2', port: 9 } }), { host: '10.0.0.2', port: 9 });
  assert.deepEqual(adapterFor({ type: 'x', adapter: { port: 9 } }), { host: '127.0.0.1', port: 9 });
  assert.equal(adapterFor({ type: 'x', adapter: { command: 'a', port: 9, host: 'h' } }).host, 'h');
  assert.throws(() => adapterFor({ name: 'n', type: 'x', adapter: {} }), /"n": "adapter" needs/);
  assert.throws(() => adapterFor({ type: 'cobol' }), /Unknown debug type "cobol"/);
});

test('launchArguments drops TextMason-only keys; formatError fills variables', () => {
  assert.deepEqual(launchArguments({ name: 'a', type: 't', request: 'launch', adapter: {}, debugServer: 1, debugPort: 2, program: 'p' }), { name: 'a', type: 't', request: 'launch', program: 'p' });
  assert.equal(formatError({ body: { error: { format: 'Bad {path} {other}', variables: { path: '/x' } } } }), 'Bad /x {other}');
  assert.equal(formatError({ body: { error: { format: 'No vars {a}' } } }), 'No vars {a}');
  assert.equal(formatError({ message: 'cancelled' }), 'cancelled');
  assert.equal(formatError({ command: 'next' }), 'next failed');
});

test('breakpointList validates renderer input', () => {
  assert.deepEqual(breakpointList([{ line: 3, condition: 'x > 1', hitCondition: '', logMessage: 'v={x}', column: 2, junk: 1 }, { line: 4, column: 'a' }]), [{ line: 3, column: 2, condition: 'x > 1', logMessage: 'v={x}' }, { line: 4 }]);
  assert.throws(() => breakpointList('x'), /array/);
  assert.throws(() => breakpointList([{ line: 0 }]), /positive integer/);
  assert.throws(() => breakpointList([null]), /positive integer/);
});

test('externalTerminalCandidates: Windows starts the program itself (no cmd.exe parsing); POSIX single-quotes everything', () => {
  const req = { args: ['python', 'my file.py', "it's", '%PATH%', 'a^b!', '"q"', '~', '[x]'], cwd: '/w d', env: { A: 'x y', B: null } };
  assert.deepEqual(externalTerminalCandidates(req, 'win32'), [['python', ['my file.py', "it's", '%PATH%', 'a^b!', '"q"', '~', '[x]'], { windowsHide: false }]]);
  const mac = externalTerminalCandidates(req, 'darwin');
  assert.equal(mac[0][0], 'osascript');
  assert.equal(mac[0][1][1], 'tell application "Terminal" to do script "cd \'/w d\' && env \'A=x y\' -u \'B\' \'python\' \'my file.py\' \'it\'\\\\\'\'s\' \'%PATH%\' \'a^b!\' \'\\"q\\"\' \'~\' \'[x]\'; echo; echo \'[process exited — press Enter]\'; read -r _"');
  const linux = externalTerminalCandidates({ args: ['a'] }, 'linux');
  assert.deepEqual(linux.map((c) => c[0]), ['x-terminal-emulator', 'gnome-terminal', 'konsole', 'xterm']);
  assert.match(linux[0][1][3], /^cd '\.' && 'a'; echo/);
  assert.match(externalTerminalCandidates({ args: [''] }, 'linux')[0][1][3], /&& ''/);
});

test('MessageReader: non-object messages, oversized headers and bodies are rejected; prototype names never substitute', () => {
  const errors = []; const r = new MessageReader((e) => errors.push(e.message));
  assert.deepEqual(r.push(new Uint8Array([...encodeMessage(null), ...encodeMessage([1]), ...encodeMessage(5), ...encodeMessage({ seq: 1 })])), [{ seq: 1 }]);
  assert.equal(errors.filter((e) => /not an object/.test(e)).length, 3);
  assert.deepEqual(r.push(bytes(`Content-Length: ${MAX_MESSAGE + 1}\r\n\r\n`)), []); assert.match(errors.at(-1), /too large/);
  assert.deepEqual(r.push(new Uint8Array(MAX_HEADER).fill(65)), []); assert.match(errors.at(-1), /header too long/);
  assert.deepEqual(r.push(encodeMessage({ seq: 2 })), [{ seq: 2 }]); // recovers after a reset
  assert.equal(substituteVariables('${constructor}|${toString}|${env:toString}|${env:__proto__}', { env: {} }), '${constructor}|${toString}||');
  assert.equal(formatError({ body: { error: { format: 42 } }, message: 7, command: 'x' }), 'x failed');
  assert.equal(formatError({ body: { error: { format: '{toString} {a}', variables: { a: 1 } } } }), '{toString} 1');
});

test('DapClient: requests, error responses, events, reverse requests, timeouts and close', async () => {
  const toClient = new PassThrough(); const fromClient = new PassThrough();
  const c = new DapClient({ timeoutMs: 200 }); c.attach(toClient, fromClient);
  const sent = []; const r = new MessageReader(); fromClient.on('data', (d) => sent.push(...r.push(d)));
  const write = (m) => toClient.write(encodeMessage(m));
  const events = []; c.on('event', (e, b) => events.push([e, b]));
  const errs = []; c.on('protocolError', (e) => errs.push(e.message));

  const p1 = c.request('threads'); const p2 = c.request('next', { threadId: 1 });
  await new Promise((res) => setImmediate(res));
  assert.deepEqual(sent.map((m) => [m.seq, m.command]), [[1, 'threads'], [2, 'next']]);
  write({ seq: 1, type: 'response', request_seq: 1, command: 'threads', success: true, body: { threads: [] } });
  write({ seq: 2, type: 'response', request_seq: 2, command: 'next', success: false, message: 'notStopped' });
  write({ seq: 3, type: 'response', request_seq: 99, success: true });
  const p2r = assert.rejects(p2, /notStopped/);
  const p3 = c.request('scopes'); await new Promise((res) => setImmediate(res));
  write({ seq: 30, type: 'response', request_seq: 3, success: true, body: 'odd' }); write({ seq: 31, type: 'event', body: {} });
  write({ seq: 4, type: 'event', event: 'stopped' });
  assert.deepEqual(await p1, { threads: [] });
  await p2r;
  assert.deepEqual(await p3, {});
  assert.deepEqual(events, [['stopped', {}]]);

  write({ seq: 5, type: 'request', command: 'weird', arguments: {} });
  c.reverse = async (cmd) => (cmd === 'ok' ? null : { processId: 5 });
  await new Promise((res) => setTimeout(res, 20));
  write({ seq: 6, type: 'request', command: 'runInTerminal' }); write({ seq: 7, type: 'request', command: 'ok' });
  await new Promise((res) => setTimeout(res, 20));
  const responses = sent.filter((m) => m.type === 'response');
  assert.deepEqual(responses.map((m) => [m.request_seq, m.success, m.message || m.body]), [[5, false, 'Unsupported request "weird"'], [6, true, { processId: 5 }], [7, true, {}]]);

  await assert.rejects(c.request('source'), /timed out after 200 ms/);
  toClient.write(bytes('Bad: 1\r\n\r\n')); await new Promise((res) => setImmediate(res));
  assert.equal(errs.length, 1);
  const pending = c.request('scopes');
  let closed = null; c.on('close', (why) => { closed = why; });
  toClient.end(); toClient.destroy();
  await assert.rejects(pending, /closed the connection/);
  assert.match(closed, /closed/);
  await assert.rejects(c.request('threads'), /not running/);
  c.close('again'); c.send({ type: 'event' });
  fromClient.emit('error', new Error('x'));
});
