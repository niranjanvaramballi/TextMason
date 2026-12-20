// Integration tests for the Token Minimizer sample: installed with ExtensionService and run in a real
// extension host (child_process.fork stands in for Electron's utilityProcess), then run through the Rust
// build's host files (crates/tm-ext/host, laid out as node.rs writes them) over newline-delimited JSON.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fork, spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { ExtensionService } from '../../src/main/extensions.mjs';
import { validateManifest } from '../../src/core/extManifest.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SAMPLE = path.join(ROOT, 'docs', 'examples', 'extensions', 'token-minimizer');
const HOST = path.join(ROOT, 'src', 'main', 'extHost.mjs');
const ID = 'textmason-samples.token-minimizer';
const require = createRequire(import.meta.url);
const TM = require(path.join(SAMPLE, 'core.js'));
const pkg = JSON.parse(fs.readFileSync(path.join(SAMPLE, 'package.json'), 'utf8'));
const appVersion = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')).version;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(fn, ms = 8000) { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await fn(); if (v) return v; await sleep(25); } throw new Error('condition not met in time'); }
const gracefulKill = (cp) => { if (cp.connected) cp.disconnect(); setTimeout(() => cp.kill(), 3000).unref(); return true; };

const JS = `// header comment
/** jsdoc */
function add(a, b) {
    // eslint-disable-next-line no-console
    console.log("http://x.y // not a comment");   // trailing
    return a + b;
}
`;
const EXPECTED = TM.minimize(JS, TM.presetOptions('code', true), 'c').out;

test('token minimizer: manifest passes the TextMason validator', () => {
  const v = validateManifest(pkg, { appVersion });
  assert.deepEqual(v.errors, []); assert.deepEqual(v.warnings, []);
  assert.deepEqual(v.manifest.permissions, ['clipboard']);
  assert.ok(validateManifest(pkg, { appVersion: '0.1.0' }).errors.some((e) => /requires TextMason/.test(e)), 'needs the 0.2 API');
});

test('token minimizer: every command through ExtensionService and the extension host', async () => {
  const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-ext-minimizer-'));
  const events = []; const forks = []; let clip = ''; let settings = {};
  const ui = { edits: [], executed: [], pick: null, answer: (p) => p.items[0] ?? null };
  const renderer = {
    'message.show': (p) => ui.answer(p),
    quickPick: (p) => (ui.pick == null ? null : p.items.findIndex((i) => i.label === ui.pick)),
    'editor.edit': (p) => { ui.edits.push(p); return true; },
    'command.execute': (p) => { ui.executed.push(p.command); return true; }
  };
  const svc = new ExtensionService({
    root: path.join(userData, 'extensions'), appVersion, restartDelay: 50, rendererTimeout: 2000,
    getSettings: () => settings, clipboard: { readText: () => clip, writeText: (t) => { clip = t; } },
    fork: () => {
      const cp = fork(HOST, [], { serialization: 'advanced', stdio: ['ignore', 'ignore', 'pipe', 'ipc'] }); forks.push(cp);
      return { postMessage: (m) => cp.connected && cp.send(m), on: (ev, fn) => cp.on(ev, fn), kill: () => gracefulKill(cp) };
    },
    emit: (e) => {
      events.push(e);
      if (e.type === 'request' && renderer[e.method]) setImmediate(() => svc.respond(e.rid, { result: renderer[e.method](e.params) }));
    }
  });
  const shown = (re) => events.some((e) => e.type === 'request' && e.method === 'message.show' && re.test(e.params.message));
  const status = () => events.filter((e) => e.type === 'notify' && e.method === 'status.update').map((e) => e.params).at(-1);
  try {
    const info = await svc.inspect(SAMPLE);
    assert.equal(info.id, ID); assert.equal(info.hasCode, true);
    assert.deepEqual(info.permissions.map((p) => p.id), ['clipboard']);
    await svc.install(info.token);
    assert.deepEqual(await svc.activate('onStartup'), [ID]);
    await until(() => svc.list().find((x) => x.id === ID).state === 'active');
    const c = await svc.contributions();
    assert.deepEqual(c.commands.map((x) => x.id), pkg.contributes.commands.map((x) => x.id));
    assert.equal(c.menus['editor/context'].length, 3);
    assert.ok(c.keybindings.some((k) => k.command === 'tokenMinimizer.copy' && k.key === 'Ctrl+Alt+M'));
    assert.equal(svc.config()['tokenMinimizer.preset'], 'code');

    assert.equal(await svc.executeCommand('tokenMinimizer.copy'), null, 'no document open');
    await until(() => shown(/open a file/));

    const uri = 'file:///ws/src/add.js';
    svc.docEvent('docOpen', { uri, path: '/ws/src/add.js', languageId: 'javascript', version: 1, text: JS });
    svc.docEvent('active', { uri, selections: [{ startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }] });
    const st = await until(() => { const s = status(); return s && s.visible && /^Tokens \d.* → \d/.test(s.text) && s; });
    assert.equal(st.command, 'tokenMinimizer.showStats');

    let r = await svc.executeCommand('tokenMinimizer.copy');
    assert.equal(clip, EXPECTED);
    assert.ok(!/header comment|jsdoc|trailing/.test(clip) && clip.includes('"http://x.y // not a comment"') && clip.includes('eslint-disable-next-line'));
    assert.equal(r.lang, 'c'); assert.ok(r.after < r.before);
    await until(() => shown(/Copied minimized file: .* tokens \(−\d+%\)/));

    svc.docEvent('active', { uri, selections: [{ startLineNumber: 3, startColumn: 1, endLineNumber: 7, endColumn: 2 }] });
    await sleep(50);
    await svc.executeCommand('tokenMinimizer.copyMarkdown');
    assert.match(clip, /^add\.js \(lines 3-7\)\n```javascript\nfunction add\(a, b\) \{[\s\S]*\}\n```\n$/);

    ui.answer = (p) => (p.items.includes('Undo') ? 'Undo' : null);
    await svc.executeCommand('tokenMinimizer.replace');
    const sel = ui.edits.at(-1).edits;
    assert.equal(sel.length, 1); assert.equal(sel[0].range.startLineNumber, 3); assert.equal(sel[0].range.endLineNumber, 7);
    assert.equal(sel[0].text, TM.minimize(JS.split('\n').slice(2, 7).join('\n'), TM.presetOptions('code'), 'c').out);
    await until(() => ui.executed.includes('edit.undo'));

    svc.docEvent('active', { uri, selections: [] });
    await sleep(50);
    await svc.executeCommand('tokenMinimizer.replace');
    const whole = ui.edits.at(-1).edits[0];
    assert.deepEqual(whole.range, { startLineNumber: 1, startColumn: 1, endLineNumber: 8, endColumn: 1 });
    assert.equal(whole.text, EXPECTED);

    ui.answer = (p) => p.items[0] ?? null;
    clip = '';
    const stats = await svc.executeCommand('tokenMinimizer.showStats');
    assert.ok(stats.steps.some((s) => s.id === 'com' && s.saved > 0));
    await until(() => shown(/Comments −\d+.*Language: C/));
    await until(() => clip === EXPECTED);  // the Copy Minimized button

    ui.pick = 'logs';
    assert.equal(await svc.executeCommand('tokenMinimizer.choosePreset'), 'logs');
    await svc.executeCommand('tokenMinimizer.copy');
    assert.ok(clip.includes('// header comment'), 'logs preset keeps code comments');
    ui.pick = null;
    assert.equal(await svc.executeCommand('tokenMinimizer.choosePreset'), null, 'cancelled');
    ui.pick = 'code'; await svc.executeCommand('tokenMinimizer.choosePreset');

    const logUri = 'file:///ws/app.log';
    svc.docEvent('docOpen', { uri: logUri, path: '/ws/app.log', languageId: 'plaintext', version: 1, text: '2026-12-18T10:00:00.000Z INFO started\n2026-12-18T10:00:01.000Z INFO started\n' });
    svc.docEvent('active', { uri: logUri, selections: [] });
    await sleep(50);
    await svc.executeCommand('tokenMinimizer.copy');
    assert.equal(clip, 'INFO started (×2)\n', '.log files use the logs preset');

    settings = { 'tokenMinimizer.keepDirectives': false, 'tokenMinimizer.includeFileName': false };
    svc.configChanged();
    svc.docEvent('active', { uri, selections: [] });
    await sleep(100);
    await svc.executeCommand('tokenMinimizer.copy');
    assert.ok(!clip.includes('eslint-disable'), 'keepDirectives setting read');
    await svc.executeCommand('tokenMinimizer.copyMarkdown');
    assert.ok(clip.startsWith('```javascript'), 'includeFileName setting read');

    settings = { 'tokenMinimizer.statusBar': false };
    svc.configChanged();
    svc.docEvent('docChange', { uri, version: 2, text: JS + '// more\n' });
    await until(() => status().visible === false);

    const logText = events.filter((e) => e.type === 'log').map((e) => e.text).join('\n');
    assert.doesNotMatch(logText, /error|failed/i);
  } finally {
    await svc.stopHost(); for (const cp of forks) cp.kill();
    fs.rmSync(userData, { recursive: true, force: true });
  }
});

test('token minimizer: runs in the Rust build\'s extension host', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-rust-host-'));
  const src = path.join(ROOT, 'crates', 'tm-ext', 'host');
  for (const [from, to] of [['extManifest.mjs', 'core/extManifest.mjs'], ['extHost.mjs', 'main/extHost.mjs'], ['launch.mjs', 'main/launch.mjs']]) {
    fs.mkdirSync(path.dirname(path.join(dir, to)), { recursive: true }); fs.copyFileSync(path.join(src, from), path.join(dir, to));
  }
  const proc = spawn(process.execPath, [path.join(dir, 'main', 'launch.mjs')], { stdio: ['pipe', 'pipe', 'pipe'] });
  let buf = '', seq = 0, clip = '';
  const waiters = new Map(), notes = [];
  const send = (m) => proc.stdin.write(JSON.stringify(m) + '\n');
  const call = (m) => new Promise((resolve, reject) => { const id = ++seq; waiters.set(id, { resolve, reject }); send({ ...m, id }); });
  proc.stdout.on('data', (d) => {
    buf += d; let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1); if (!line) continue;
      const m = JSON.parse(line);
      if (m.t === 'res') { const w = waiters.get(m.id); waiters.delete(m.id); if (w) (m.error ? w.reject(new Error(m.error)) : w.resolve(m.result)); }
      else if (m.t === 'notify') notes.push(m);
      else if (m.t === 'req') { if (m.method === 'clipboard.write') clip = m.params.text; send({ t: 'res', id: m.id, result: m.method === 'clipboard.write' ? true : null }); }
    }
  });
  try {
    await call({ t: 'init', key: 'k1', rootPath: '/ws', config: {}, extensions: [{ id: ID, dir: SAMPLE, main: 'extension.js', activationEvents: ['onStartup'], permissions: ['clipboard'], commands: pkg.contributes.commands.map((x) => x.id) }] });
    assert.deepEqual(await call({ t: 'activate', event: 'onStartup' }), [ID]);
    const uri = 'file:///ws/main.rs';
    send({ t: 'event', name: 'docOpen', data: { uri, path: '/ws/main.rs', languageId: 'rust', version: 1, text: '// entry point\nfn main() {\n    let s = "// keep"; /* inline */\n    println!("{}", s);\n}\n' } });
    send({ t: 'event', name: 'active', data: { uri, selections: [] } });
    await sleep(100);
    const r = await call({ t: 'call', method: 'executeCommand', params: { command: 'tokenMinimizer.copy', args: [] } });
    assert.equal(clip, 'fn main() {\n let s = "// keep";\n println!("{}", s);\n}\n');
    assert.equal(r.lang, 'rust');
    await until(() => notes.some((n) => n.method === 'status.update' && n.params.visible && /^Tokens/.test(n.params.text)));
    assert.ok(notes.every((n) => n.k === 'k1'));
    assert.equal((await call({ t: 'call', method: 'status', params: {} }))[0].state, 'active');
  } finally {
    proc.stdin.end(); await sleep(200); proc.kill();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
