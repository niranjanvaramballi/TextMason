// The Token Minimizer sample in the app's extension host (crates/tm-ext/host) over newline-delimited JSON.
// Every command through the Rust service: token_minimizer_runs_every_command in crates/tm-ext/src/tests.rs.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { validateManifest } from '../../crates/tm-ext/host/core/extManifest.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const SAMPLE = path.join(ROOT, 'docs', 'examples', 'extensions', 'token-minimizer');
const ID = 'textmason-samples.token-minimizer';
const require = createRequire(import.meta.url);
const TM = require(path.join(SAMPLE, 'core.js'));
const pkg = JSON.parse(fs.readFileSync(path.join(SAMPLE, 'package.json'), 'utf8'));
const appVersion = JSON.parse(fs.readFileSync(path.join(ROOT, 'package.json'), 'utf8')).version;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(fn, ms = 8000) { const t0 = Date.now(); while (Date.now() - t0 < ms) { const v = await fn(); if (v) return v; await sleep(25); } throw new Error('condition not met in time'); }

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

test('token minimizer: runs in the extension host', async () => {
  const proc = spawn(process.execPath, [path.join(ROOT, 'crates', 'tm-ext', 'host', 'main', 'launch.mjs')], { stdio: ['pipe', 'pipe', 'pipe'] });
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
  }
});
