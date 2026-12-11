// Integration tests: ExtensionService with a real extension host process (child_process.fork stands in for
// Electron's utilityProcess; the host speaks the same protocol over either channel).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { fork } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { ExtensionService, copyTree } from '../../src/main/extensions.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SAMPLES = path.join(ROOT, 'docs', 'examples', 'extensions');
const HOST = path.join(ROOT, 'src', 'main', 'extHost.mjs');
const tmp = (p) => fs.mkdtempSync(path.join(os.tmpdir(), `tm-ext-${p}-`));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(fn, ms = 8000) { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await fn(); if (v) return v; await sleep(25); } throw new Error('condition not met in time'); }

function zipFolder(dir, prefix = '') {
  const locals = []; const cens = []; let off = 0;
  const add = (name, data) => {
    const n = Buffer.from(prefix + name); const comp = zlib.deflateRawSync(data); const crc = zlib.crc32(data);
    const lh = Buffer.alloc(30); lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(0x800, 6); lh.writeUInt16LE(8, 8); lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(comp.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(n.length, 26);
    const ch = Buffer.alloc(46); ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(0x800, 8); ch.writeUInt16LE(8, 10); ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(comp.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(n.length, 28); ch.writeUInt32LE(off, 42);
    locals.push(lh, n, comp); cens.push(ch, n); off += 30 + n.length + comp.length;
  };
  const walk = (d, rel) => { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const r = rel ? `${rel}/${e.name}` : e.name; if (e.isDirectory()) walk(path.join(d, e.name), r); else add(r, fs.readFileSync(path.join(d, e.name))); } };
  if (dir) walk(dir, ''); else add('../escape.txt', Buffer.from('x'));
  const cd = Buffer.concat(cens); const end = Buffer.alloc(22); end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(cens.length / 2, 8); end.writeUInt16LE(cens.length / 2, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...locals, cd, end]);
}
/** Close the IPC channel so the host exits by itself (and writes coverage); force it if it hangs. */
const gracefulKill = (cp) => { if (cp.connected) cp.disconnect(); setTimeout(() => cp.kill(), 3000).unref(); return true; };
function writeExt(dir, pkg, files = {}) {
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ publisher: 'test', version: '1.0.0', engines: { textmason: '^0.1.0' }, ...pkg }));
  for (const [f, s] of Object.entries(files)) { fs.mkdirSync(path.dirname(path.join(dir, f)), { recursive: true }); fs.writeFileSync(path.join(dir, f), s); }
  return dir;
}

/** A service wired to a forked host and a fake renderer that answers UI requests. */
function setup(opts = {}) {
  const userData = tmp('ud'); const events = []; const forks = [];
  const renderer = { 'message.show': (p) => p.items[0] ?? null, quickPick: () => 0, inputBox: () => 'typed', 'command.execute': (p) => `renderer ran ${p.command}`, 'editor.edit': () => true, ...opts.renderer };
  let clip = 'clip-text';
  const svc = new ExtensionService({
    root: path.join(userData, 'extensions'), appVersion: '0.1.0', restartDelay: 50, rendererTimeout: 300, confirmRisky: opts.confirmRisky,
    getSettings: () => ({ 'wordCountPlus.minWordLength': 1 }), clipboard: { readText: () => clip, writeText: (t) => { clip = t; } },
    fork: () => {
      const cp = fork(HOST, [], { serialization: 'advanced', stdio: ['ignore', 'ignore', 'pipe', 'ipc'] }); forks.push(cp);
      return { postMessage: (m) => cp.connected && cp.send(m), on: (ev, fn) => cp.on(ev, fn), kill: () => gracefulKill(cp) };
    },
    emit: (e) => {
      events.push(e);
      if (e.type === 'request' && renderer[e.method]) setImmediate(() => { try { svc.respond(e.rid, { result: renderer[e.method](e.params) }); } catch (err) { svc.respond(e.rid, { error: err.message }); } });
    },
  });
  const install = async (src) => svc.install((await svc.inspect(src)).token);
  const notes = (method) => events.filter((e) => e.type === 'notify' && e.method === method).map((e) => e.params);
  const logs = () => events.filter((e) => e.type === 'log').map((e) => e.text).join('\n');
  return { svc, events, forks, userData, install, notes, logs, clip: () => clip, done: async () => { await svc.stopHost(); for (const cp of forks) cp.kill(); } };
}

test('install samples (folder + zip), declarative contributions, host activation, command and provider round trips, disable/enable, uninstall', async () => {
  const s = setup(); const { svc } = s;
  try {
    const info = await svc.inspect(path.join(SAMPLES, 'toml-language'));
    assert.equal(info.id, 'textmason-samples.toml-language'); assert.deepEqual(info.permissions, []); assert.equal(info.hasCode, false); assert.equal(info.replaces, null);
    await svc.install(info.token);
    assert.deepEqual(await svc.activate('onStartup'), []); assert.equal(svc.host, null, 'declarative extensions never start the host');
    let c = await svc.contributions();
    const toml = c.languages.find((l) => l.id === 'toml');
    assert.deepEqual(toml.extensions, ['.toml']); assert.equal(toml.configuration.comments.lineComment, '#');
    assert.equal(c.grammars[0].format, 'monarch'); assert.ok(c.grammars[0].data.tokenizer.root.length > 5);
    assert.equal(c.snippets[0].data.Table.prefix, 'table'); assert.equal(c.hasCode, false);

    const zipDir = tmp('zip'); const zip = path.join(zipDir, 'wcp.zip'); fs.writeFileSync(zip, zipFolder(path.join(SAMPLES, 'word-count-plus'), 'word-count-plus/'));
    const wz = await svc.inspect(zip); assert.equal(wz.id, 'textmason-samples.word-count-plus'); assert.equal(wz.hasCode, true);
    await svc.install(wz.token);
    assert.ok(fs.existsSync(path.join(svc.root, 'textmason-samples.word-count-plus-1.0.0', 'extension.js')));
    assert.deepEqual(fs.readdirSync(svc.stagingDir), [], 'staging cleaned');
    const listed = svc.list(); assert.deepEqual(listed.map((x) => [x.id, x.enabled, x.state]), [['textmason-samples.toml-language', true, 'inactive'], ['textmason-samples.word-count-plus', true, 'inactive']]);
    c = await svc.contributions(); assert.equal(c.commands[0].id, 'wordCountPlus.count'); assert.equal(c.keybindings[0].key, 'Ctrl+K W'); assert.equal(c.menus['editor/context'][0].command, 'wordCountPlus.count'); assert.equal(c.hasCode, true);
    assert.equal(svc.config()['wordCountPlus.completionMinLength'], 4);

    assert.deepEqual(await svc.activate('onStartup'), ['textmason-samples.word-count-plus']);
    assert.deepEqual(await svc.activate('onStartup'), []);
    await until(() => svc.list().find((x) => x.hasCode).state === 'active');
    const uri = 'file:///ws/notes.txt';
    svc.docEvent('docOpen', { uri, path: '/ws/notes.txt', languageId: 'plaintext', version: 1, text: 'alpha beta gamma alpha' });
    svc.docEvent('active', { uri, selections: [] });
    await until(() => s.notes('status.update').some((p) => p.text === 'Words: 4' && p.visible));
    svc.docEvent('docChange', { uri, version: 2, text: 'alpha beta gamma alpha delta' }); svc.docEvent('docSave', { uri });
    await until(() => s.notes('status.update').some((p) => p.text === 'Words: 5'));
    assert.equal(await svc.executeCommand('wordCountPlus.count'), 5);
    assert.ok(s.events.some((e) => e.type === 'request' && e.method === 'message.show' && /5 words/.test(e.params.message)));
    const prov = await until(() => s.notes('provider.register').find((p) => p.kind === 'completion'));
    assert.deepEqual(prov.languages, ['plaintext', 'markdown']);
    const items = await svc.provide(prov.handle, { kind: 'completion', uri, position: { lineNumber: 1, column: 1 } });
    assert.deepEqual(items.map((i) => i.label), ['alpha', 'beta', 'gamma', 'delta']); assert.match(items[0].detail, /used 2 times/);
    svc.configChanged(); assert.equal(svc.docEvent('docClose', { uri }), true); assert.throws(() => svc.docEvent('docBogus', {}), /unknown document event/);
    assert.deepEqual((await svc.status()).map((x) => x.state), ['active']);

    await svc.setEnabled('textmason-samples.word-count-plus', false);
    assert.equal(svc.host, null); assert.ok(s.events.some((e) => e.type === 'hostReset'));
    c = await svc.contributions(); assert.equal(c.commands.length, 0, 'disabled extension contributes nothing');
    await assert.rejects(svc.executeCommand('wordCountPlus.count'), /no running extension provides/);
    assert.deepEqual(JSON.parse(fs.readFileSync(svc.stateFile, 'utf8')).extensions['textmason-samples.word-count-plus'].enabled, false);
    assert.deepEqual(await svc.status(), []);
    await svc.setEnabled('textmason-samples.word-count-plus', true);
    await until(() => svc.host && svc.list().find((x) => x.hasCode).state === 'active'); // onStartup replayed
    assert.equal(await svc.executeCommand('wordCountPlus.count'), 0);

    const again = await svc.inspect(path.join(SAMPLES, 'toml-language')); assert.equal(again.replaces, '1.0.0'); await svc.discard(again.token); await svc.discard('nope');
    await svc.uninstall('textmason-samples.toml-language');
    assert.ok(!fs.existsSync(path.join(svc.root, 'textmason-samples.toml-language-1.0.0')));
    assert.deepEqual(svc.list().map((x) => x.id), ['textmason-samples.word-count-plus']);
    await assert.rejects(svc.uninstall('textmason-samples.toml-language'), /not installed/);
    await assert.rejects(svc.setEnabled('nope.nope', true), /not installed/);
    await assert.rejects(svc.install('bad-token'), /nothing staged/);
    await svc.reload(); assert.equal(svc.list().length, 1);
    const fresh = new ExtensionService({ root: svc.root, appVersion: '0.1.0', fork: () => null, emit: () => {} });
    assert.equal((await fresh.scan())[0].enabled, true, 'state persisted across restarts');
  } finally { await s.done(); }
});

test('install rejects unsafe or invalid packages and keeps nothing behind', async () => {
  const s = setup(); const { svc } = s; const dir = tmp('bad');
  try {
    const evil = path.join(dir, 'evil.zip'); fs.writeFileSync(evil, zipFolder(null));
    await assert.rejects(svc.inspect(evil), /path traversal/);
    assert.deepEqual(fs.existsSync(svc.stagingDir) ? fs.readdirSync(svc.stagingDir) : [], []);
    await assert.rejects(svc.inspect(path.join(dir, 'missing')), /not found/);
    fs.writeFileSync(path.join(dir, 'a.txt'), 'x'); await assert.rejects(svc.inspect(path.join(dir, 'a.txt')), /folder or a \.zip/);
    if (process.platform !== 'win32') await assert.rejects(svc.inspect('/dev/null'), /folder or a \.zip/);
    const big = path.join(dir, 'big.zip'); fs.writeFileSync(big, ''); fs.truncateSync(big, 101 * 1024 * 1024); await assert.rejects(svc.inspect(big), /larger than 100 MB/);
    const nopkg = path.join(dir, 'nopkg.zip'); const two = tmp('two'); fs.writeFileSync(path.join(two, 'x.txt'), 'x'); fs.writeFileSync(nopkg, zipFolder(two)); await assert.rejects(svc.inspect(nopkg), /no readable package.json/);
    await assert.rejects(svc.inspect(writeExt(path.join(dir, 'old'), { name: 'old', engines: { textmason: '^9.0.0' } })), /requires TextMason \^9\.0\.0/);
    await assert.rejects(svc.inspect(writeExt(path.join(dir, 'nomain'), { name: 'nomain', main: 'gone.js', activationEvents: ['onStartup'] })), /main file not found: gone.js/);
    if (process.platform !== 'win32') {
      const linked = writeExt(path.join(dir, 'linked'), { name: 'linked' }); fs.symlinkSync('/etc/hostname', path.join(linked, 'link'));
      await assert.rejects(s.install(linked), /symbolic links are not allowed/);
      assert.ok(!fs.existsSync(path.join(svc.root, 'test.linked-1.0.0')));
    }
    if (process.platform !== 'win32') { const fifo = writeExt(path.join(dir, 'fifo'), { name: 'fifo' }); fs.mkdirSync(path.join(fifo, '.git')); fs.writeFileSync(path.join(fifo, '.git', 'HEAD'), 'x'); await copyTree(fifo, path.join(dir, 'fifo-copy')); assert.ok(!fs.existsSync(path.join(dir, 'fifo-copy', '.git'))); }
    await assert.rejects(copyTree(path.join(SAMPLES, 'toml-language'), path.join(dir, 'capped'), { maxBytes: 10 }), /larger than/);
    // broken installs are listed as invalid and cannot be enabled
    writeExt(path.join(svc.root, 'test.broken-1.0.0'), { name: 'broken', engines: { textmason: '^5.0.0' } });
    fs.mkdirSync(path.join(svc.root, 'junk')); fs.writeFileSync(path.join(svc.root, 'stray.txt'), '');
    writeExt(path.join(svc.root, 'test.dup-1.0.0'), { name: 'dup' }); writeExt(path.join(svc.root, 'test.dup-2.0.0'), { name: 'dup', version: '2.0.0' });
    const list = await svc.scan();
    assert.deepEqual(list.map((x) => [x.id, x.state, x.enabled]), [['test.broken', 'invalid', false], ['test.dup', 'inactive', true]]);
    await assert.rejects(svc.setEnabled('test.broken', true), /cannot be enabled/);
    assert.match(s.logs(), /junk: cannot read package.json/); assert.match(s.logs(), /test.dup: ignoring/);
  } finally { await s.done(); }
});

test('permissions are enforced by main for workspace and clipboard APIs; workspaceContains activation', async () => {
  const s = setup(); const { svc } = s; const src = tmp('perm'); const ws = tmp('ws');
  fs.writeFileSync(path.join(ws, 'Cargo.toml'), '[package]'); fs.mkdirSync(path.join(ws, 'node_modules', 'x'), { recursive: true }); fs.writeFileSync(path.join(ws, 'node_modules', 'x', 'skip.zig'), '');
  const code = (perm) => `exports.activate = (api) => { if (api.extension.id === 'test.reader') api.commands.registerCommand('writer.reserved', () => 1); return api.commands.registerCommand('${perm}.try', async (what, arg) => {
    if (what === 'read') return api.workspace.fs.readFile(arg); if (what === 'write') { await api.workspace.fs.writeFile(arg, 'written'); return 'ok'; }
    if (what === 'open') return (await api.workspace.openTextDocument(arg)).getText(); if (what === 'clip') { await api.env.clipboard.writeText('from ext'); return api.env.clipboard.readText(); }
    if (what === 'edit') return api.editor.edit([]); if (what === 'pick') return [await api.window.showQuickPick(['a']), await api.window.showInputBox()];
    if (what === 'run') return api.commands.executeCommand('text.upper'); if (what === 'tool') return api.commands.executeCommand('tools.run1');
    if (what === 'status') { const a = api.window.createStatusBarItem(); a.command = 'tools.run1'; a.text = 'bad'; a.show(); const b = api.window.createStatusBarItem(); b.command = '${perm}.try'; b.text = 'good'; b.show(); return 'shown'; }
    if (what === 'forge') return new Promise((resolve) => { process.send?.({ t: 'req', id: 99999, ext: 'nobody.nobody', method: 'fs.read', params: {} }); setTimeout(() => resolve('sent'), 50); });
  }); };`;
  try {
    await s.install(writeExt(path.join(src, 'reader'), { name: 'reader', main: 'main.js', activationEvents: ['workspaceContains:**/*.toml', 'workspaceContains:*.zig'], permissions: ['workspace.read'] }, { 'main.js': code('reader') }));
    await s.install(writeExt(path.join(src, 'writer'), { name: 'writer', main: 'main.js', activationEvents: [], permissions: ['workspace.read', 'workspace.write', 'clipboard'], contributes: { commands: [{ id: 'writer.try', title: 'Try' }, { id: 'writer.reserved', title: 'Reserved' }] } }, { 'main.js': code('writer') }));
    assert.deepEqual(await svc.setWorkspace(null), []);
    assert.deepEqual(await svc.setWorkspace(ws), ['test.reader']);
    await until(() => svc.list().find((x) => x.id === 'test.reader').state === 'active');
    const run = (cmd, ...args) => svc.executeCommand(cmd, args);
    assert.equal(await run('reader.try', 'read', 'Cargo.toml'), '[package]');
    assert.equal(await run('reader.try', 'open', path.join(ws, 'Cargo.toml')), '[package]');
    await assert.rejects(run('reader.try', 'read', '../outside.txt'), /outside the workspace folder/);
    await assert.rejects(run('reader.try', 'write', 'x.txt'), /needs the "workspace.write" permission/);
    await assert.rejects(run('reader.try', 'clip'), /needs the "clipboard" permission/);
    assert.equal(await run('writer.try', 'write', 'sub/new.txt'), 'ok'); assert.equal(fs.readFileSync(path.join(ws, 'sub', 'new.txt'), 'utf8'), 'written');
    assert.equal(await run('writer.try', 'clip'), 'from ext'); assert.equal(s.clip(), 'from ext');
    assert.deepEqual(await run('writer.try', 'pick'), ['a', 'typed']);
    assert.equal(await run('writer.try', 'run'), 'renderer ran text.upper');
    await assert.rejects(run('writer.try', 'tool'), /executeCommand may run only the extension's own commands/);
    await assert.rejects(svc.handleHostRequest('test.writer', 'command.execute', { command: 'tools.run1' }), /command tools.run1 is not allowed for extensions/);
    assert.equal(await run('writer.try', 'status'), 'shown');
    const items = s.notes('status.update').filter((p) => p.visible); assert.deepEqual(items.map((p) => [p.text, p.command]), [['bad', null], ['good', 'writer.try']]);
    assert.match(s.logs(), /status bar item: command tools.run1 is not allowed/);
    assert.match(s.logs(), /\[test.reader\] cannot register writer.reserved: it belongs to test.writer/);
    assert.equal(await run('writer.try', 'edit'), true);
    assert.equal(await run('writer.try', 'forge'), 'sent');
    await until(() => /ignored a message to TextMason that did not come from the extension host itself \(claimed extension: nobody.nobody\)/.test(s.logs()));
    if (process.platform !== 'win32') { // links inside the workspace must not lead outside it
      const outside = tmp('outside'); fs.writeFileSync(path.join(outside, 'secret.txt'), 'secret');
      fs.symlinkSync(outside, path.join(ws, 'out')); fs.symlinkSync(path.join(outside, 'secret.txt'), path.join(ws, 'pw')); fs.symlinkSync(path.join(outside, 'nothing-yet'), path.join(ws, 'dangling'));
      await assert.rejects(run('reader.try', 'read', 'out/secret.txt'), /outside the workspace folder \(through a link\)/);
      await assert.rejects(run('reader.try', 'read', 'pw'), /through a link/);
      await assert.rejects(run('writer.try', 'write', 'out/new/deeper.txt'), /through a link/);
      await assert.rejects(run('writer.try', 'write', 'dangling'), /cannot resolve/);
      assert.ok(!fs.existsSync(path.join(outside, 'new')) && !fs.existsSync(path.join(outside, 'nothing-yet')));
    }
    await svc.setWorkspace(null); await assert.rejects(run('writer.try', 'read', 'Cargo.toml'), /no workspace folder is open/);
    assert.equal(svc.respond(424242, {}), false);
    await assert.rejects(svc.handleHostRequest('test.writer', 'bogus', {}), /unknown request bogus/);
    await assert.rejects(svc.handleHostRequest('nobody.nobody', 'fs.read', {}), /unknown extension/);
  } finally { await s.done(); }
});

test('a crashing extension does not take others down: host restarts with backoff, crasher is quarantined', async () => {
  const s = setup({ renderer: { 'editor.edit': undefined } }); const { svc } = s; const src = tmp('crash');
  try {
    await s.install(writeExt(path.join(src, 'steady'), { name: 'steady', main: 'main.js', activationEvents: ['onStartup'], permissions: ['workspace.write'], contributes: { commands: [{ id: 'steady.ping', title: 'Ping' }, { id: 'steady.edit', title: 'Edit' }] } }, { 'main.js': `
      exports.activate = (api) => { api.commands.registerCommand('steady.ping', () => 'pong'); api.commands.registerCommand('steady.edit', () => api.editor.edit([])); api.languages.registerHoverProvider('plaintext', { provideHover: () => new Promise(() => {}) }); };
      exports.deactivate = () => require('fs').writeFileSync(require('path').join(__dirname, 'deactivated'), 'yes');` }));
    await svc.activate('onStartup');
    assert.equal(await svc.executeCommand('steady.ping'), 'pong');
    const hover = await until(() => s.notes('provider.register').find((p) => p.kind === 'hover'));
    assert.equal(await svc.provide(hover.handle, { kind: 'hover', uri: 'u', position: { lineNumber: 1, column: 1 } }), null);
    assert.match(s.logs(), /hover provider \d+: timed out after 1500 ms/);
    await assert.rejects(svc.executeCommand('steady.edit'), /editor.edit timed out/);
    const first = svc.host;
    s.forks.at(-1).kill('SIGKILL'); // a crash, as if an extension had killed the host
    await until(() => s.events.some((e) => e.type === 'hostReset'));
    assert.match(s.logs(), /extension host exited unexpectedly.*\n.*restarting extension host in 50 ms/);
    await until(() => svc.host && svc.host !== first);
    await until(() => svc.list().find((x) => x.id === 'test.steady').state === 'active');
    assert.equal(await svc.executeCommand('steady.ping'), 'pong', 'other extensions keep working after a host crash');

    // crash during activation: that extension is quarantined, the others come back
    await s.install(writeExt(path.join(src, 'bomb'), { name: 'bomb', main: 'main.js', activationEvents: ['onLanguage:bomb'] }, { 'main.js': 'exports.activate = () => new Promise(() => {});' }));
    await svc.activate('onStartup');
    const bombing = svc.activate('onLanguage:bomb').catch(() => {});
    await until(() => svc.list().find((x) => x.id === 'test.bomb').state === 'activating'); s.forks.at(-1).kill('SIGKILL'); await bombing;
    await until(() => svc.list().find((x) => x.id === 'test.bomb').state === 'crashed');
    assert.match(s.logs(), /not restarting test.bomb until it is re-enabled/);
    await until(() => svc.host && svc.list().find((x) => x.id === 'test.steady').state === 'active');
    assert.equal(await svc.executeCommand('steady.ping'), 'pong');
    assert.deepEqual(await svc.activate('onLanguage:bomb'), [], 'quarantined extension is not activated again');

    await svc.stopHost();
    assert.equal(fs.readFileSync(path.join(svc.root, 'test.steady-1.0.0', 'deactivated'), 'utf8'), 'yes', 'deactivate() runs on shutdown');
    await svc.stopHost(); // idempotent
    assert.deepEqual(await svc.provide(1, { kind: 'other' }), null);
    // a host that dies during start-up is logged, the backoff grows and resets after a healthy minute
    svc.crashes = 0; svc.hostStarted = Date.now() - 61000;
    svc.fork = () => { const cp = fork(HOST, [], { serialization: 'advanced', stdio: 'ignore', execArgv: ['--eval', 'process.exit(3)'] }); s.forks.push(cp); return { postMessage: (m) => cp.connected && cp.send(m), on: (ev, fn) => cp.on(ev, fn), kill: () => gracefulKill(cp) }; };
    svc.maxRestartDelay = 60;
    await svc.ensureHost().catch(() => {});
    await until(() => /extension host failed to start: extension host stopped/.test(s.logs()));
    await until(() => (s.logs().match(/restarting extension host in 60 ms/g) || []).length >= 1);
    await svc.stopHost();
  } finally { await s.done(); }
});

test('IPC handlers validate arguments; installExtensions wires IPC, the utilityProcess and quit; UDL grammars, themes and conflicts', async () => {
  const { extensionHandlers, installExtensions } = await import('../../src/main/extensions.mjs');
  const userData = tmp('wire'); const handlers = {}; const appEvents = {}; const emitted = []; let quits = 0;
  const app = { getVersion: () => '0.1.0', on: (ev, fn) => { appEvents[ev] = fn; }, quit: () => { quits++; } };
  const utilityProcess = { fork: (entry, args, opts) => { assert.equal(opts.serviceName, 'TextMason Extension Host'); const cp = fork(entry, args, { serialization: 'advanced', stdio: 'ignore' }); return { postMessage: (m) => cp.connected && cp.send(m), on: (ev, fn) => cp.on(ev, fn), kill: () => gracefulKill(cp) }; } };
  const svc = installExtensions({ app, utilityProcess, clipboard: { readText: () => '', writeText: () => {} }, handle: (ch, fn) => { handlers[ch] = fn; }, emit: (ch, p) => emitted.push([ch, p]), userData, getSettings: () => ({ 'x.size': 9 }), hostPath: HOST });
  assert.deepEqual(Object.keys(handlers).sort(), Object.keys(extensionHandlers(svc)).sort());
  const src = tmp('wire-src');
  const udl = { id: 'kini2', name: 'Kini', lineComment: ';', keywords: { keyword: ['section'] } };
  writeExt(path.join(src, 'langs'), { name: 'langs', displayName: 'A langs', contributes: { languages: [{ id: 'kini2', extensions: ['.kini2'] }], grammars: [{ language: 'kini2', format: 'udl', path: 'g.json' }], themes: [{ id: 'dusk', path: 't.json' }, { id: 'gone', path: 'missing.json' }], commands: [{ id: 'same.cmd', title: 'A' }], settings: [{ key: 'x.size', type: 'number', default: 1 }] } }, { 'g.json': JSON.stringify(udl), 't.json': '{ "base": "vs-dark", "rules": [] }' });
  writeExt(path.join(src, 'other'), { name: 'other', main: 'm.js', activationEvents: ['onLanguage:kini2'], contributes: { commands: [{ id: 'same.cmd', title: 'B' }] } }, { 'm.js': 'exports.activate = (api) => api.commands.registerCommand("other.lang", () => api.workspace.getConfiguration("x").get("size"));' });
  try {
    assert.deepEqual(await handlers['ext:list'](), []);
    for (const name of ['langs', 'other']) { const info = await handlers['ext:inspect'](path.join(src, name)); await handlers['ext:install'](info.token); }
    const discard = await handlers['ext:inspect'](path.join(src, 'langs')); assert.equal(await handlers['ext:discard'](discard.token), true);
    const c = await handlers['ext:contributions']();
    assert.equal(c.grammars[0].format, 'udl'); assert.equal(c.grammars[0].data.id, 'kini2'); assert.deepEqual(c.themes.map((t) => t.id), ['dusk']);
    assert.equal(c.commands.length, 1); assert.equal(c.commands[0].extension, 'test.langs');
    const logs = emitted.filter(([ch, p]) => ch === 'ext:event' && p.type === 'log').map(([, p]) => p.text).join('\n');
    assert.match(logs, /command "same.cmd" is already provided by test.langs/); assert.match(logs, /theme gone: cannot read missing.json/);
    assert.deepEqual(await handlers['ext:activate']('onLanguage:kini2'), ['test.other']);
    assert.equal(await handlers['ext:executeCommand']('other.lang'), 9);
    assert.equal(await handlers['ext:executeCommand']('other.lang', 'not-an-array'), 9);
    assert.deepEqual(await handlers['ext:setWorkspace'](null), []); assert.deepEqual(await handlers['ext:setWorkspace'](src), []);
    assert.equal(await handlers['ext:docEvent']('docOpen', { uri: 'u', text: '' }), true);
    assert.equal(await handlers['ext:provide'](1, { kind: 'hover' }), null);
    assert.equal(await handlers['ext:respond'](1, null), false); assert.equal(handlers['ext:configChanged'](), true);
    await assert.rejects(handlers['ext:activate']('workspaceContains:*'), /invalid activation event/);
    await assert.rejects(handlers['ext:activate']('bogus'), /invalid activation event/);
    assert.throws(() => handlers['ext:inspect'](''), /path must be a non-empty string/);
    assert.throws(() => handlers['ext:install'](5), /token must be/); assert.throws(() => handlers['ext:discard'](), /token must be/);
    assert.throws(() => handlers['ext:uninstall'](null), /id must be/); assert.throws(() => handlers['ext:setEnabled']({}, true), /id must be/);
    assert.throws(() => handlers['ext:executeCommand'](''), /command must be/); assert.throws(() => handlers['ext:provide']('1', {}), /handle must be an integer/);
    assert.throws(() => handlers['ext:provide'](1, []), /params must be an object/); assert.throws(() => handlers['ext:docEvent']('docOpen', null), /data must be an object/);
    assert.throws(() => handlers['ext:respond']('x'), /rid must be an integer/); await assert.rejects(handlers['ext:setWorkspace'](7), /root must be/);
    // renderer answers: result, error, and an answer for a request that already timed out
    const pending = svc.askRenderer('test.other', 'quickPick', {}, 0); const rid = svc.rendererSeq;
    assert.equal(handlers['ext:respond'](rid, { error: 'user closed it' }), true); await assert.rejects(pending, /user closed it/);
    const ok = svc.askRenderer('test.other', 'inputBox', {}, 0); handlers['ext:respond'](svc.rendererSeq, {}); assert.equal(await ok, null);
    // quitting with a running host: deactivate first, then quit once
    let prevented = 0; appEvents['before-quit']({ preventDefault: () => { prevented++; } });
    await until(() => quits === 1); assert.equal(prevented, 1); assert.equal(svc.host, null);
    appEvents['before-quit']({ preventDefault: () => { prevented++; } }); assert.equal(prevented, 1);
    await handlers['ext:setEnabled']('test.other', false); await handlers['ext:uninstall']('test.other'); await handlers['ext:reload']();
    assert.deepEqual((await handlers['ext:list']()).map((x) => x.id), ['test.langs']);
  } finally { await svc.stopHost(); }
});

test('install uses the copy staged at inspect time; process.spawn/network need the native confirmation', async () => {
  const asked = []; let answer = false;
  const s = setup({ confirmRisky: async (info) => { asked.push(info); return answer; } }); const { svc } = s; const src = tmp('stage');
  try {
    const dir = writeExt(path.join(src, 'net'), { name: 'net', permissions: ['network', 'clipboard', 'process.spawn'], description: 'original' }, { 'data.txt': 'inspected' });
    const info = await svc.inspect(dir);
    fs.writeFileSync(path.join(dir, 'data.txt'), 'swapped after inspect'); fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ name: 'net', publisher: 'test', version: '1.0.0', engines: { textmason: '^0.1.0' }, permissions: [] }));
    await assert.rejects(svc.install(info.token), /installation cancelled/);
    assert.deepEqual(asked.map((a) => [a.id, a.permissions]), [['test.net', ['network', 'process.spawn']]]);
    assert.deepEqual(svc.list(), []); assert.deepEqual(fs.readdirSync(svc.stagingDir), []);
    fs.writeFileSync(path.join(dir, 'data.txt'), 'inspected'); fs.writeFileSync(path.join(dir, 'package.json'), JSON.stringify({ name: 'net', publisher: 'test', version: '1.0.0', engines: { textmason: '^0.1.0' }, permissions: ['network'] }));
    const again = await svc.inspect(dir); fs.writeFileSync(path.join(dir, 'data.txt'), 'swapped after inspect');
    answer = true; await svc.install(again.token);
    assert.equal(fs.readFileSync(path.join(svc.root, 'test.net-1.0.0', 'data.txt'), 'utf8'), 'inspected', 'the staged copy is installed, not the source as it is now');
    assert.deepEqual(svc.list()[0].permissions.map((p) => p.id), ['network']);
    const quiet = await svc.inspect(writeExt(path.join(src, 'quiet'), { name: 'quiet', permissions: ['clipboard'] })); asked.length = 0;
    await svc.install(quiet.token); assert.deepEqual(asked, [], 'no native dialog without process.spawn or network');
    const fresh = new ExtensionService({ root: tmp('default'), appVersion: '0.1.0', fork: () => null, emit: () => {} });
    await assert.rejects(fresh.install((await fresh.inspect(dir)).token), /installation cancelled/, 'without a confirmation callback risky installs are refused');
  } finally { await s.done(); }
});

test('riskyInstallDialog asks through Electron and installExtensions honours a test trust answer', async () => {
  const { riskyInstallDialog, installExtensions } = await import('../../src/main/extensions.mjs');
  const calls = []; const win = {};
  const dialog = { showMessageBox: async (w, o) => { calls.push([w, o]); return { response: calls.length === 1 ? 0 : 1 }; } };
  const ask = riskyInstallDialog(dialog, () => win); const info = { id: 'a.b', displayName: 'AB', version: '1.0.0', permissions: ['process.spawn', 'network'] };
  assert.equal(await ask(info), true); assert.equal(await ask(info), false);
  assert.equal(calls[0][0], win); assert.match(calls[0][1].message, /Install AB 1\.0\.0\? It asks to start other programs \(child processes\) and connect to the network/); assert.equal(calls[0][1].cancelId, 1);
  assert.equal(await riskyInstallDialog(dialog)(info), false); assert.equal(calls[2][0], undefined);
  const app = { getVersion: () => '0.1.0', on: () => {} };
  for (const [answer, expected] of [['trust', true], ['cancel', false]]) {
    const svc = installExtensions({ app, utilityProcess: {}, handle: () => {}, emit: () => {}, userData: tmp('ta'), trustAnswer: answer });
    assert.equal(await svc.confirmRisky(info), expected);
  }
});
