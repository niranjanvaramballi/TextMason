// Integration tests: LspManager/LspServer against a fake language server process and, when installed
// globally, the real typescript-language-server.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { LspManager, LspServer, registerLspIpc, which, REQUEST_METHODS } from '../../src/main/lsp.mjs';
import { pathToUri, applyTextEdits } from '../../src/core/lspProtocol.mjs';

const FAKE = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'fixtures', 'fake-lsp-server.mjs');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-lsp-'));
const W = (...p) => path.join(tmp, ...p);
fs.mkdirSync(W('proj', 'src'), { recursive: true });
fs.writeFileSync(W('proj', 'root.marker'), '');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function setup({ env = {}, settings = {}, ...opts } = {}) {
  const events = [];
  const s = { 'lsp.enabled': true, 'lsp.log': 'verbose', 'lsp.servers': { fake: { command: process.execPath, args: [FAKE], languages: ['plaintext'], rootPatterns: ['root.marker'], settings: { fake: { level: 2 } }, initializationOptions: { a: 1 } } }, ...settings };
  const trust = { isTrusted: async () => false, request: async () => true };
  const mgr = new LspManager({ emit: (e) => events.push(e), getSettings: () => s, env: { ...process.env, ...env }, backoffMs: 20, trust: () => trust, ...opts });
  const until = async (pred, ms = 8000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { const hit = events.find(pred); if (hit) return hit; await sleep(20); } throw new Error('timeout waiting; events: ' + JSON.stringify(events.map((e) => e.type + ':' + (e.state || e.path || ''))).slice(0, 800)); };
  return { mgr, events, until, settings: s, trust };
}
const A = W('proj', 'src', 'a.txt'); const B = W('proj', 'src', 'b.txt');
const pos = (line, character) => ({ position: { line, character } });

test('fake server: lifecycle, sync, completion, hover, definition, references, symbols, diagnostics, rename', async () => {
  const { mgr, events, until } = setup();
  const info = await mgr.open({ path: A, languageId: 'plaintext', text: 'def foo\nfoo bad\n', version: 1, folder: tmp });
  assert.equal(info.name, 'fake'); assert.equal(info.root, W('proj')); assert.equal(info.state, 'starting');
  assert.equal(await mgr.open({ path: W('x.md'), languageId: 'markdown', text: '', version: 1 }), null, 'no server for language');
  const ready = await until((e) => e.type === 'state' && e.state === 'ready');
  assert.equal(ready.capabilities.hoverProvider, true);
  const diag = await until((e) => e.type === 'diagnostics' && e.path === A);
  assert.equal(diag.diagnostics.length, 1); assert.deepEqual(diag.diagnostics[0].range.start, { line: 1, character: 4 });
  await mgr.open({ path: B, languageId: 'plaintext', text: 'use foo here\n', version: 1, folder: tmp });
  assert.equal(mgr.list().length, 1, 'same root → same server'); assert.equal(mgr.list()[0].documents, 2);

  // incremental change: replace "bad" with "ok" and wait for diagnostics to clear
  events.length = 0;
  assert.equal(mgr.change({ path: A, version: 2, changes: [{ range: { start: { line: 1, character: 4 }, end: { line: 1, character: 7 } }, text: 'ok' }] }), true);
  await until((e) => e.type === 'diagnostics' && e.path === A && e.diagnostics.length === 0);
  assert.equal(mgr.change({ path: W('none.txt'), version: 1, changes: [] }), false);

  const comp = await mgr.request(A, 'textDocument/completion', pos(1, 0));
  assert.ok(comp.items.some((i) => i.label === 'foo') && comp.items.some((i) => i.insertTextFormat === 2));
  const resolved = await mgr.request(A, 'completionItem/resolve', comp.items[0]);
  assert.match(resolved.detail, /detail of/);
  assert.match((await mgr.request(A, 'textDocument/hover', pos(1, 1))).contents.value, /\*\*foo\*\*/);
  const def = await mgr.request(B, 'textDocument/definition', pos(0, 5));
  assert.deepEqual(def, { uri: pathToUri(A), range: { start: { line: 0, character: 4 }, end: { line: 0, character: 7 } } });
  const refs = await mgr.request(A, 'textDocument/references', { ...pos(0, 5), context: { includeDeclaration: true } });
  assert.equal(refs.length, 3);
  assert.deepEqual((await mgr.request(A, 'textDocument/documentSymbol', {})).map((s) => s.name), ['foo']);
  assert.equal((await mgr.workspaceSymbol('fo'))[0].path, A);
  assert.equal((await mgr.request(A, 'textDocument/signatureHelp', pos(0, 0))).activeParameter, 1);
  assert.equal((await mgr.request(A, 'textDocument/documentHighlight', pos(0, 5))).length, 2);
  assert.equal(await mgr.request(W('none.txt'), 'textDocument/hover', pos(0, 0)), null);

  const prep = await mgr.request(A, 'textDocument/prepareRename', pos(0, 5));
  assert.equal(prep.placeholder, 'foo');
  const edit = await mgr.request(A, 'textDocument/rename', { ...pos(0, 5), newName: 'bar' });
  assert.equal(applyTextEdits('def foo\nfoo ok\n', edit.changes[pathToUri(A)]), 'def bar\nbar ok\n');
  assert.equal(applyTextEdits('use foo here\n', edit.changes[pathToUri(B)]), 'use bar here\n');

  // code action → resolve gives the edit
  const actions = await mgr.request(A, 'textDocument/codeAction', { range: diag.diagnostics[0].range, context: { diagnostics: diag.diagnostics } });
  const act = await mgr.request(A, 'codeAction/resolve', actions[0]);
  assert.equal(act.edit.documentChanges[0].edits[0].newText, 'good');

  // formatting (full sync of trailing whitespace) + save with text
  mgr.change({ path: A, version: 3, changes: [{ text: 'def foo   \n' }] });
  const fmt = await mgr.request(A, 'textDocument/formatting', { options: { tabSize: 4, insertSpaces: true } });
  assert.equal(applyTextEdits('def foo   \n', fmt), 'def foo\n');
  assert.equal(mgr.save({ path: A }), true); assert.equal(mgr.save({ path: W('none.txt') }), false);
  await until((e) => e.type === 'log' && e.lines.some((l) => l.includes('saved 11')));

  // close: server forgets the doc, renderer markers cleared
  assert.equal(mgr.close({ path: B }), true); assert.equal(mgr.close({ path: B }), false);
  assert.ok(events.some((e) => e.type === 'diagnostics' && e.path === B && e.diagnostics.length === 0));
  const logs = events.filter((e) => e.type === 'log').flatMap((e) => e.lines).join('\n');
  assert.match(logs, /→ textDocument\/didOpen/); assert.match(logs, /← response #/); assert.match(logs, /settings \{"fake":\{"level":2\}\}/);
  await mgr.dispose();
  assert.ok(events.some((e) => e.type === 'state' && e.state === 'stopped'));
  assert.equal(mgr.running(), false);
});

test('fake server: server→client requests, progress, messages, errors, cancel and timeouts', async () => {
  const { mgr, events, until } = setup({ timeoutMs: 300, rendererTimeoutMs: 200 });
  await mgr.open({ path: A, languageId: 'plaintext', text: 'x', version: 1, folder: W('proj') });
  const exec = (command, args) => mgr.request(A, 'workspace/executeCommand', { command, arguments: args });
  assert.deepEqual(await exec('configuration', ['fake.level']), [2, { fake: { level: 2 } }]);
  assert.deepEqual(await exec('configuration', ['missing.key']), [null, { fake: { level: 2 } }]);

  // applyEdit is answered by the renderer through lsp:respond
  const p = exec('applyEdit', [{ changes: {} }]);
  const ask = await until((e) => e.type === 'request' && e.method === 'workspace/applyEdit');
  assert.equal(ask.name, 'fake'); assert.equal(mgr.respond(ask.id, { applied: true }), true); assert.equal(mgr.respond(ask.id, {}), false);
  assert.deepEqual(await p, { applied: true });
  // no renderer answer → defaults after the timeout
  assert.deepEqual(await exec('applyEdit', [{ changes: {} }]), { applied: false, failureReason: 'timed out' });
  assert.equal(await exec('showMessageRequest'), null);

  events.length = 0;
  await exec('register');
  assert.ok(events.some((e) => e.type === 'state' && e.registrations?.includes('workspace/didChangeWatchedFiles')));
  assert.deepEqual(mgr.list()[0].registrations, []);
  assert.deepEqual(events.find((e) => e.type === 'progress').value, { kind: 'begin', title: 'Indexing' });
  assert.equal((await exec('unknown')).code, -32601, 'unknown server→client request gets MethodNotFound');
  await exec('showMessage');
  assert.deepEqual(events.find((e) => e.type === 'message'), { type: 'message', name: 'fake', level: 2, text: 'hello' });
  await exec('garbage'); // bad header, bad JSON and an orphan response are survived
  await until((e) => e.type === 'log' && e.lines.some((l) => l.includes('Bad message')));
  await assert.rejects(exec('fail'), /command failed/);
  await assert.rejects(exec('hang'), /timed out after 300 ms/);

  // cancellation by renderer token
  const pending = mgr.request(A, 'workspace/executeCommand', { command: 'hang' }, 42);
  await sleep(50); assert.equal(mgr.cancel(42), true); assert.equal(mgr.cancel(42), false);
  await assert.rejects(pending, /cancelled/);
  await until((e) => e.type === 'log' && e.lines.some((l) => l.includes('$/cancelRequest')));
  await mgr.dispose();
});

test('fake server: crash → restart with backoff (max 3), documents re-opened; manual restart and stop', async () => {
  const marker = W('crash.flag');
  const { mgr, events, until } = setup({ env: { FAKE_LSP_CRASH_FILE: marker, FAKE_LSP_SYNC: '1' }, settings: { 'lsp.log': 'error' } });
  await mgr.open({ path: A, languageId: 'plaintext', text: 'bad', version: 1, folder: W('proj') });
  await until((e) => e.type === 'diagnostics');
  // full sync: the server receives the whole text
  mgr.change({ path: A, version: 2, changes: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 3 } }, text: 'fine' }] });
  await until((e) => e.type === 'diagnostics' && e.diagnostics.length === 0);
  // crash: restart re-opens the document with its latest text
  events.length = 0;
  await assert.rejects(mgr.request(A, 'workspace/executeCommand', { command: 'crash' }), /exited/);
  await until((e) => e.type === 'state' && e.state === 'error' && /restarting/.test(e.detail));
  await until((e) => e.type === 'state' && e.state === 'ready');
  await until((e) => e.type === 'diagnostics' && e.path === A);
  assert.equal(mgr.list()[0].restarts, 1);
  // the server keeps dying on open → gives up after 3 restarts
  fs.writeFileSync(marker, '');
  await mgr.request(A, 'workspace/executeCommand', { command: 'crash' }).catch(() => {});
  await until((e) => e.type === 'state' && e.state === 'error' && /after 3 restarts/.test(e.detail), 10000);
  assert.ok(events.some((e) => e.type === 'log' && e.lines.some((l) => /Exited unexpectedly/.test(l))));
  await assert.rejects(mgr.request(A, 'textDocument/hover', pos(0, 0)), /exited|not running/);
  fs.unlinkSync(marker);
  const key = mgr.list()[0].key;
  assert.equal(await mgr.restart(key), true); assert.equal(await mgr.restart('nope'), false);
  await until((e) => e.type === 'state' && e.state === 'ready' && e.restarts === 0);
  assert.equal(await mgr.stopServer(key), true); assert.equal(await mgr.stopServer(key), false);
  assert.equal(mgr.list().length, 0); assert.equal(mgr.doc(A), null);
});

test('fake server: unresponsive shutdown is killed; stop while starting; missing command; disabled; configure', async () => {
  const { mgr, events, until, settings } = setup({ env: { FAKE_LSP_HANG_SHUTDOWN: '1' }, settings: { 'lsp.log': 'info' } });
  await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  await until((e) => e.type === 'state' && e.state === 'ready');
  const t0 = Date.now(); await mgr.dispose(); assert.ok(Date.now() - t0 >= 900, 'waited for shutdown then killed');
  // stop while still starting
  await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1 });
  await mgr.dispose();
  assert.ok(events.some((e) => e.type === 'log' && e.lines.some((l) => l.includes('[fake] Starting'))));
  // reopen same doc twice in a ready server (language change) → close + open
  await mgr.open({ path: A, languageId: 'plaintext', text: 'bad', version: 1, folder: W('proj') });
  await mgr.open({ path: A, languageId: 'plaintext', text: 'bad bad', version: 2, folder: W('proj') });
  await until((e) => e.type === 'diagnostics' && e.diagnostics.length === 2);
  // configure: same command keeps the server and pushes settings; changed args restart it; disabling stops all
  settings['lsp.servers'].fake.settings = { fake: { level: 3 } };
  await mgr.configure(); assert.equal(mgr.list().length, 1);
  settings['lsp.servers'].fake.args = [FAKE, '--x'];
  await mgr.configure(); await sleep(1500); assert.equal(mgr.list().length, 0);
  await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1 });
  settings['lsp.enabled'] = false; await mgr.configure(); assert.equal(mgr.list().length, 0);
  assert.equal(await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1 }), null);
  settings['lsp.enabled'] = true;
  // a command that cannot be spawned: error, retries, gives up
  settings['lsp.servers'] = { broken: { command: process.execPath, languages: ['plaintext'] } };
  const { mgr: m2, until: u2 } = setup({ settings: { 'lsp.servers': { broken: { command: W('proj', 'root.marker'), languages: ['plaintext'] } } } });
  fs.chmodSync(W('proj', 'root.marker'), 0o755);
  await m2.open({ path: A, languageId: 'plaintext', text: '', version: 1 });
  await u2((e) => e.type === 'state' && e.state === 'error' && /after 3/.test(e.detail || ''), 10000);
  await m2.dispose();
  // availability uses PATH lookup
  const { mgr: m3 } = setup({ settings: { 'lsp.servers': {} }, env: { PATH: '/nonexistent', HOME: '/nonexistent' } });
  assert.ok(m3.available().every((c) => c.path === null || c.path.startsWith('/usr')));
  assert.equal(await m3.open({ path: W('a.go'), languageId: 'go', text: '', version: 1 }), null);
  await m3.dispose();
});

test('fake server: pull diagnostics (3.17) on open, change and refresh; unchanged and failed pulls', async () => {
  const { mgr, events, until } = setup({ env: { FAKE_LSP_PULL: '1' }, pullDelayMs: 10 });
  await mgr.open({ path: A, languageId: 'plaintext', text: 'bad bad', version: 1, folder: W('proj') });
  assert.equal((await until((e) => e.type === 'diagnostics' && e.path === A)).diagnostics.length, 2);
  events.length = 0;
  mgr.change({ path: A, version: 2, changes: [{ text: 'bad' }] });
  assert.equal((await until((e) => e.type === 'diagnostics')).diagnostics.length, 1);
  events.length = 0;
  await mgr.request(A, 'workspace/executeCommand', { command: 'refresh' });
  await sleep(150);
  assert.equal(events.filter((e) => e.type === 'diagnostics').length, 0, 'unchanged result keeps the markers');
  mgr.change({ path: A, version: 3, changes: [{ text: 'PULLFAIL' }] });
  await until((e) => e.type === 'log' && e.lines.some((l) => l.includes('server cancelled')));
  mgr.change({ path: A, version: 4, changes: [{ text: 'x' }] }); mgr.close({ path: A }); // pending pull is dropped
  await sleep(100);
  await mgr.dispose();
});

test('fake server: initialize error → error state, no restart loop', async () => {
  const { mgr, events, until } = setup({ env: { FAKE_LSP_INIT_FAIL: '1' } });
  await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  assert.match((await until((e) => e.type === 'state' && e.state === 'error')).detail, /no toolchain/);
  await sleep(300);
  assert.equal(events.filter((e) => e.type === 'state' && e.state === 'starting').length, 1);
  await assert.rejects(mgr.request(A, 'textDocument/hover', pos(0, 0)), /no toolchain/);
  await mgr.dispose();
});

test('IPC: validation and routing', async () => {
  const handlers = new Map(); const { mgr, until } = setup();
  registerLspIpc((ch, fn) => handlers.set(ch, fn), mgr);
  const call = (ch, ...a) => handlers.get(ch)(...a);
  assert.throws(() => call('lsp:open', null), /object/);
  assert.throws(() => call('lsp:open', { path: '', languageId: 'x', version: 1 }), /path/);
  assert.throws(() => call('lsp:open', { path: A, languageId: 'plaintext', version: 1.5 }), /version/);
  const info = await call('lsp:open', { path: A, languageId: 'plaintext', text: 'def foo', version: 1, folder: W('proj') });
  assert.equal(info.name, 'fake'); assert.equal((await call('lsp:open', { path: B, languageId: 'plaintext', version: 1, folder: 5 })).name, 'fake');
  await until((e) => e.type === 'state' && e.state === 'ready');
  assert.throws(() => call('lsp:change', { path: A, version: 2, changes: 'x' }), /array/);
  assert.equal(call('lsp:change', { path: A, version: 2, changes: [{ text: 'def foo\nfoo' }, { range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, text: 1 }] }), true);
  assert.throws(() => call('lsp:change', { path: A, version: 3, changes: [{ range: 'x', text: '' }] }), /range/);
  assert.equal(call('lsp:save', A), true);
  assert.throws(() => call('lsp:request', A, 'workspace/fileOperations', {}), /not allowed/);
  assert.equal((await call('lsp:request', A, 'textDocument/hover', pos(1, 1), 7)).contents.kind, 'markdown');
  assert.equal(await call('lsp:request', A, 'textDocument/documentSymbol', undefined, 'tok').then((r) => r.length), 1);
  assert.equal(call('lsp:cancel', 7), false); assert.throws(() => call('lsp:cancel', 'x'), /integer/);
  assert.equal((await call('lsp:workspaceSymbol', 'foo')).length, 1); assert.deepEqual(await call('lsp:workspaceSymbol'), [{ ...(await call('lsp:workspaceSymbol', ''))[0] }]);
  const st = call('lsp:servers'); assert.equal(st.running.length, 1); assert.ok(st.available.some((c) => c.id === 'fake' && c.path === process.execPath));
  assert.equal(call('lsp:respond', 99, undefined), false);
  assert.equal(await call('lsp:configure'), true);
  assert.throws(() => call('lsp:outside', 'x'), /array/);
  assert.deepEqual(call('lsp:outside', [A, '/etc/hosts']), ['/etc/hosts']);
  assert.equal(call('lsp:close', B), true);
  const key = st.running[0].key;
  assert.equal(await call('lsp:restart', key), true);
  assert.equal(await call('lsp:stop', key), true);
  assert.ok(REQUEST_METHODS.has('textDocument/rename'));
});

// Real servers (installed globally with npm i -g typescript typescript-language-server / pyright); skipped when absent.
test('security: workspace/applyEdit outside the workspace (also through a symlink) is refused; inside is forwarded', async () => {
  const { mgr, events, until } = setup({ rendererTimeoutMs: 2000 });
  await mgr.open({ path: A, languageId: 'plaintext', text: 'x', version: 1, folder: W('proj') });
  const exec = (command, args) => mgr.request(A, 'workspace/executeCommand', { command, arguments: args });
  const edit = (uri) => ({ changes: { [uri]: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: 'x' }] } });
  const outsideDir = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-lsp-out-')); fs.writeFileSync(path.join(outsideDir, 'rc'), '');
  fs.symlinkSync(outsideDir, W('proj', 'link'));
  for (const target of [path.join(outsideDir, 'rc'), W('proj', 'link', 'rc'), W('proj', '..', 'x.txt')]) {
    assert.deepEqual(await exec('applyEdit', [edit(pathToUri(target))]), { applied: false, failureReason: 'Edits outside the workspace are not allowed' }, target);
  }
  assert.equal((await exec('applyEdit', [edit('untitled:x')])).applied, false);
  assert.ok(!events.some((e) => e.type === 'request'), 'nothing reached the renderer');
  await until((e) => e.type === 'log' && e.lines.some((l) => l.includes('Refused workspace/applyEdit')));
  // inside the workspace (including a file that does not exist yet) and an open document elsewhere are fine
  const p = exec('applyEdit', [{ changes: { ...edit(pathToUri(W('proj', 'src', 'new', 'n.txt'))).changes, ...edit(pathToUri(A)).changes } }]);
  const ask = await until((e) => e.type === 'request' && e.method === 'workspace/applyEdit'); mgr.respond(ask.id, { applied: true });
  assert.deepEqual(await p, { applied: true });
  assert.deepEqual(mgr.outside([A, path.join(outsideDir, 'rc'), 'relative.txt']), [path.join(outsideDir, 'rc'), 'relative.txt']);
  await mgr.dispose(); fs.rmSync(outsideDir, { recursive: true, force: true }); fs.unlinkSync(W('proj', 'link'));
});

test('security: a server inside the workspace needs trust; refused trust does not start it', async () => {
  const bin = W('proj', 'bin'); fs.mkdirSync(bin, { recursive: true });
  const script = path.join(bin, 'ls.sh'); fs.writeFileSync(script, `#!/bin/sh\nexec "${process.execPath}" "${FAKE}"\n`); fs.chmodSync(script, 0o755);
  for (const command of [script, './bin/ls.sh']) {
    const { mgr, events, trust } = setup({ settings: { 'lsp.servers': { local: { command, languages: ['plaintext'], rootPatterns: ['root.marker'] } } } });
    const asked = []; trust.request = async (dir, reason) => { asked.push([dir, reason]); return false; };
    assert.equal(await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') }), null);
    assert.equal(await mgr.open({ path: B, languageId: 'plaintext', text: '', version: 1, folder: W('proj') }), null, 'asked once per session');
    assert.equal(asked.length, 1); assert.equal(asked[0][0], W('proj')); assert.match(asked[0][1], /Start language server ls\.sh from this folder/);
    assert.ok(events.some((e) => e.type === 'message' && /not trusted/.test(e.text))); assert.equal(mgr.list().length, 0);
    trust.request = async () => true; await mgr.configure(); // settings change: ask again
    assert.equal((await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') })).name, 'local');
    await mgr.dispose();
  }
  const { mgr: m4 } = setup({ settings: { 'lsp.servers': { local: { command: './bin/none.sh', languages: ['plaintext'] } } } });
  assert.equal(await m4.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') }), null);
  const { mgr: m5, trust: t5 } = setup(); t5.request = () => Promise.reject(new Error('no dialog'));
  assert.equal(await m5.prepare({ id: 'x', resolved: script }, W('proj')), null, 'a failing dialog counts as refused');
});

test('security: typescript-language-server gets an explicit tsserver path; workspace TypeScript only when trusted', async () => {
  const g = W('global'); const tsls = path.join(g, 'bin', 'typescript-language-server');
  const gjs = path.join(g, 'lib', 'node_modules', 'typescript', 'lib', 'tsserver.js');
  const root = W('tsws'); const ljs = path.join(root, 'node_modules', 'typescript', 'lib', 'tsserver.js');
  const { mgr, trust } = setup(); mgr.folder = root;
  const c = { id: 'typescript', resolved: tsls };
  fs.mkdirSync(root, { recursive: true });
  assert.equal(await mgr.prepare(c, root), null, 'no TypeScript at all → tsgo preset');
  fs.mkdirSync(path.dirname(ljs), { recursive: true }); fs.writeFileSync(ljs, '');
  const asked = []; trust.request = async (d, r) => { asked.push(r); return false; };
  assert.equal(await mgr.prepare(c, root), null, 'only a workspace copy and trust refused');
  assert.match(asked[0], /tsserver\.js/);
  trust.request = async () => true;
  assert.equal((await mgr.prepare(c, root)).initializationOptions.tsserver.path, ljs);
  fs.mkdirSync(path.dirname(gjs), { recursive: true }); fs.writeFileSync(gjs, '');
  assert.equal((await mgr.prepare(c, root)).initializationOptions.tsserver.path, gjs, 'untrusted folder: global TypeScript');
  trust.isTrusted = async () => true;
  assert.equal((await mgr.prepare(c, root)).initializationOptions.tsserver.path, ljs, 'trusted folder: its own TypeScript');
  const user = { ...c, initializationOptions: { tsserver: { path: '/opt/ts/tsserver.js' } } };
  assert.equal((await mgr.prepare(user, root)).initializationOptions.tsserver.path, '/opt/ts/tsserver.js', 'user setting wins');
  await mgr.dispose();
});

test('robustness: oversized message fails the server; close while opening leaves no document; idle server stops', async () => {
  const { mgr, until, trust } = setup({ idleMs: 50 });
  await mgr.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  await until((e) => e.type === 'state' && e.state === 'ready');
  mgr.request(A, 'workspace/executeCommand', { command: 'huge' }).catch(() => {});
  assert.match((await until((e) => e.type === 'state' && e.state === 'error')).detail, /exceeds/);
  await mgr.dispose();
  // close while the trust dialog is still open
  let answer; trust.request = () => new Promise((r) => { answer = r; });
  const { mgr: m2, trust: t2 } = setup({ idleMs: 50, settings: { 'lsp.servers': { local: { command: path.join(W('proj', 'bin'), 'ls.sh'), languages: ['plaintext'], rootPatterns: ['root.marker'] } } } });
  t2.request = trust.request;
  const pending = m2.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  await sleep(20); assert.equal(m2.close({ path: A }), false); answer(true);
  assert.equal(await pending, null); assert.equal(m2.doc(A), null);
  // last document closed → server stops after the idle delay
  const { mgr: m3, until: u3 } = setup({ idleMs: 50 });
  await m3.open({ path: A, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  await u3((e) => e.type === 'state' && e.state === 'ready');
  await m3.open({ path: B, languageId: 'plaintext', text: '', version: 1, folder: W('proj') });
  m3.close({ path: A }); await sleep(120); assert.equal(m3.list().length, 1, 'still has a document');
  m3.close({ path: B }); await u3((e) => e.type === 'state' && e.state === 'stopped');
  assert.equal(m3.list().length, 0);
  await m2.dispose(); await m3.dispose();
});

test('robustness: a batch shim with an unsafe argument is not started (Windows)', async () => {
  const { mgr, events } = setup({ platform: 'win32' });
  const s = new LspServer({ id: 'bat', resolved: 'C:\\nope\\ls.bat', args: ['%USERPROFILE%'], languages: [] }, tmp, mgr);
  await assert.rejects(s.start(), /cannot be passed safely/);
  assert.equal(s.state, 'error'); assert.ok(events.some((e) => e.type === 'state' && e.state === 'error'));
});

const realSetup = () => setup({ settings: { 'lsp.servers': {}, 'lsp.log': 'error' }, timeoutMs: 30000 });
test('real TypeScript server (typescript-language-server or TypeScript 7): completion, hover, cross-file definition, diagnostics, rename', { timeout: 90000 }, async (t) => {
  const dir = W('ts'); fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'tsconfig.json'), '{"compilerOptions":{"strict":true}}');
  const lib = 'export function greet(name: string): string {\n  return "hi " + name;\n}\n';
  const main = 'import { greet } from "./lib";\nconst n: number = greet("a");\ngreet("b").toUpperCase();\n';
  const LIB = path.join(dir, 'lib.ts'); const MAIN = path.join(dir, 'main.ts');
  fs.writeFileSync(LIB, lib); fs.writeFileSync(MAIN, main);
  const { mgr, until } = realSetup();
  const info = await mgr.open({ path: LIB, languageId: 'typescript', text: lib, version: 1, folder: tmp });
  if (!info) return t.skip('no TypeScript language server on PATH');
  assert.equal(info.root, dir);
  await mgr.open({ path: MAIN, languageId: 'typescript', text: main, version: 1, folder: tmp });
  try {
    await until((e) => e.type === 'state' && e.state === 'ready', 30000);
    const diag = await until((e) => e.type === 'diagnostics' && e.path === MAIN && e.diagnostics.length > 0, 30000);
    assert.match(diag.diagnostics[0].message, /not assignable to type 'number'/);
    const comp = await mgr.request(MAIN, 'textDocument/completion', pos(2, 11));
    assert.ok((comp.items || comp).some((i) => i.label === 'toUpperCase'));
    const hover = await mgr.request(MAIN, 'textDocument/hover', pos(2, 1));
    assert.match(JSON.stringify(hover.contents), /greet\(name: string\): string/);
    const def = await mgr.request(MAIN, 'textDocument/definition', pos(2, 1));
    const loc = Array.isArray(def) ? def[0] : def;
    assert.equal(loc.uri || loc.targetUri, pathToUri(LIB));
    const edit = await mgr.request(LIB, 'textDocument/rename', { ...pos(0, 17), newName: 'welcome' });
    const files = Object.keys(edit.changes || {}).concat((edit.documentChanges || []).map((d) => d.textDocument.uri));
    assert.ok(files.includes(pathToUri(LIB)) && files.includes(pathToUri(MAIN)), files.join());
  } finally { await mgr.dispose(); }
});
test('real pyright: diagnostics, hover, definition across files', { timeout: 90000, skip: !which('pyright-langserver') && 'pyright not installed (npm i -g pyright)' }, async () => {
  const dir = W('py'); fs.mkdirSync(dir, { recursive: true }); fs.writeFileSync(path.join(dir, 'pyproject.toml'), '');
  const lib = 'def greet(name: str) -> str:\n    return "hi " + name\n';
  const main = 'from lib import greet\nx: int = greet("a")\n';
  const LIB = path.join(dir, 'lib.py'); const MAIN = path.join(dir, 'main.py');
  fs.writeFileSync(LIB, lib); fs.writeFileSync(MAIN, main);
  const { mgr, until } = realSetup();
  try {
    assert.equal((await mgr.open({ path: MAIN, languageId: 'python', text: main, version: 1, folder: tmp })).name, 'python');
    const diag = await until((e) => e.type === 'diagnostics' && e.path === MAIN && e.diagnostics.length > 0, 60000);
    assert.match(diag.diagnostics.map((d) => d.message).join(), /str.*int|int.*str/);
    assert.match(JSON.stringify((await mgr.request(MAIN, 'textDocument/hover', pos(1, 10))).contents), /greet/);
    const def = await mgr.request(MAIN, 'textDocument/definition', pos(1, 10));
    assert.equal((Array.isArray(def) ? def[0] : def).uri ?? def[0].targetUri, pathToUri(LIB));
  } finally { await mgr.dispose(); }
});

test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
