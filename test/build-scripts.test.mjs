// Release and test tooling: the portable .zip writer and the Tauri UAT driver's pure helpers.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import vm from 'node:vm';
import { spawnSync } from 'node:child_process';
import { zip, portableEntries, readme } from '../scripts/portable-zip.mjs';
import { toFunctionBody, verdict, macKey } from './uat/run-tauri.mjs';
import { findMarkers, MARKERS } from '../scripts/no-test-hooks.mjs';

/** Independent reader: walks the central directory and inflates every entry, checking sizes and CRCs. */
function unzip(buf) {
  const end = buf.lastIndexOf(Buffer.from([0x50, 0x4b, 0x05, 0x06]));
  const count = buf.readUInt16LE(end + 10); let p = buf.readUInt32LE(end + 16); const out = {};
  for (let i = 0; i < count; i++) {
    assert.equal(buf.readUInt32LE(p), 0x02014b50);
    const crc = buf.readUInt32LE(p + 16); const csize = buf.readUInt32LE(p + 20); const size = buf.readUInt32LE(p + 24);
    const nlen = buf.readUInt16LE(p + 28); const xlen = buf.readUInt16LE(p + 30); const clen = buf.readUInt16LE(p + 32); const off = buf.readUInt32LE(p + 42);
    const name = buf.subarray(p + 46, p + 46 + nlen).toString('utf8');
    assert.equal(buf.readUInt32LE(off), 0x04034b50);
    const start = off + 30 + buf.readUInt16LE(off + 26) + buf.readUInt16LE(off + 28);
    const data = zlib.inflateRawSync(buf.subarray(start, start + csize));
    assert.equal(data.length, size); assert.equal(zlib.crc32(data), crc);
    out[name] = data; p += 46 + nlen + xlen + clen;
  }
  return out;
}

test('portable zip holds the executable, the marker and a README, all intact', () => {
  const exe = Buffer.concat([Buffer.from('MZ'), Buffer.alloc(200000, 7)]);
  const files = unzip(zip(portableEntries(exe, '9.8.7')));
  assert.deepEqual(Object.keys(files), ['textmason.exe', 'portable', 'README.txt']);
  assert.ok(files['textmason.exe'].equals(exe));
  assert.match(files.portable.toString(), /data/);
  const r = files['README.txt'].toString();
  assert.match(r, /TextMason 9\.8\.7/); assert.match(r, /"data" folder/); assert.match(r, /WebView2/);
  assert.ok(!/[^\r]\n/.test(r), 'README uses Windows line endings');
});

test('portable zip is readable by the system unzip tool when there is one', (t) => {
  if (spawnSync('unzip', ['-v']).status !== 0) return t.skip('no unzip on this system');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-zip-')); const f = path.join(dir, 'p.zip');
  fs.writeFileSync(f, zip(portableEntries(Buffer.from('exe bytes'), '1.0.0'), new Date(2026, 11, 16, 10, 30, 0)));
  const r = spawnSync('unzip', ['-t', f]); fs.rmSync(dir, { recursive: true, force: true });
  assert.equal(r.status, 0, r.stdout.toString());
  assert.match(r.stdout.toString(), /No errors detected/);
});

test('README names the version', () => assert.match(readme('0.2.0'), /^TextMason 0\.2\.0 - portable/));

test('page scripts return the value of their last statement, as Electron executeJavaScript did', async () => {
  const run = (src) => new vm.Script(`(async () => { ${toFunctionBody(src)} })()`).runInNewContext({ window: {} });
  assert.equal(await run('1 + 2'), 3);
  assert.equal(await run('(async () => { return 5; })()'), 5);
  assert.equal(await run('// comment first\n(async () => 6)();\n'), 6);
  assert.equal(await run('window.x = []; window.x.push(1); window.x.length'), 1);
  assert.equal(await run('const a = 2; const b = 3; a * b;'), 6);
  assert.equal(await run('if (true) { window.y = 1 }'), undefined);
  assert.equal(await run('"a;b".length'), 3);
});

test('verdict: passes only when every step passed or was skipped and the page logged no errors', () => {
  assert.equal(verdict({ a: 'PASS', b: 'SKIP no bash', consoleErrors: [], errorSteps: [] }).ok, true);
  assert.equal(verdict({ a: 'PASS', b: 'FAIL {}', consoleErrors: [] }).ok, false);
  assert.equal(verdict({ a: 'PASS', consoleErrors: ['boom'] }).ok, false);
  assert.equal(verdict({ a: 'PASS', errorSteps: ['x: 1'] }).ok, false);
  assert.equal(verdict({ fatal: 'no page' }).ok, false);
  assert.equal(verdict({ consoleErrors: [] }).ok, false, 'no steps at all is a failure');
  const denied = '%c  ERR color: #f33 The request is not allowed by the user agent or the platform in the current context, possibly because the user denied permission. @ write';
  const r = verdict({ a: 'PASS', consoleErrors: [denied], errorSteps: [`step: ${denied} || ${denied}`] });
  assert.deepEqual([r.ok, r.ignored], [true, 2], 'the synthetic-input clipboard refusal is not a page error');
  assert.equal(verdict({ a: 'PASS', errorSteps: [`step: ${denied} || TypeError: x is undefined`] }).ok, false);
  const v = verdict({ a: 'PASS', b: 'SKIP x', c: 'ERROR y' });
  assert.deepEqual([v.total, v.skipped, v.failed.map(([k]) => k)], [3, 1, ['c']]);
});

test('release check finds the UAT driver markers in a binary and nothing in a clean one', () => {
  assert.deepEqual(findMarkers(Buffer.concat([Buffer.alloc(64), Buffer.from('xxTEXTMASON_UATyy'), Buffer.from('tm_uat_reply')])), MARKERS);
  assert.deepEqual(findMarkers(Buffer.from('TEXTMASON_USER tm_invoke')), []);
});

test('PC document keys become their Mac equivalents only on macOS', () => {
  assert.equal(macKey('Home', ['cmd'], 'darwin'), 'Up');
  assert.equal(macKey('End', ['cmd', 'shift'], 'darwin'), 'Down');
  assert.equal(macKey('Home', [], 'darwin'), 'Home');
  assert.equal(macKey('Home', ['ctrl'], 'linux'), 'Home');
  assert.equal(macKey('A', ['cmd'], 'darwin'), 'A');
});
