// Unit tests: scripts/marketplace-entry.mjs (reproducible packaging, entry building, index update) and the
// published example index against its JSON Schema.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { packFolder, zipFiles, readManifest, buildEntry, upsert } from '../scripts/marketplace-entry.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const samples = path.join(root, 'docs', 'examples', 'extensions');
const market = path.join(root, 'docs', 'marketplace');
const script = path.join(root, 'scripts', 'marketplace-entry.mjs');
const URLS = { download: 'https://example.com/x.zip', homepage: 'https://example.com' };

test('packFolder is reproducible and holds only the extension files', () => {
  const a = packFolder(path.join(samples, 'word-count-plus'));
  assert.deepEqual(a, packFolder(path.join(samples, 'word-count-plus')));
  const names = []; // names in the zip's central directory
  for (let i = a.indexOf('PK\x01\x02'); i >= 0; i = a.indexOf('PK\x01\x02', i + 46)) names.push(a.toString('utf8', i + 46, i + 46 + a.readUInt16LE(i + 28)));
  names.sort();
  assert.deepEqual(names, ['extension.js', 'package.json']);
  assert.equal(readManifest(a).name, 'word-count-plus');
  assert.throws(() => packFolder(os.tmpdir() + path.sep + 'definitely-missing-' + Date.now()), /ENOENT/);
  const empty = fs.mkdtempSync(path.join(os.tmpdir(), 'mkt-empty-'));
  assert.throws(() => packFolder(empty), /no package.json/);
});

test('buildEntry reads the manifest, hashes the zip and insists on https links', () => {
  const zip = packFolder(path.join(samples, 'toml-language'));
  const e = buildEntry(zip, { ...URLS, icon: 'https://example.com/i.png' });
  assert.equal(e.id, 'textmason-samples.toml-language');
  assert.equal(e.name, 'TOML Language');
  assert.deepEqual(e.engines, { textmason: '>=0.1.0 <1' });
  assert.deepEqual(e.permissions, []);
  assert.equal(e.sha256, crypto.createHash('sha256').update(zip).digest('hex'));
  assert.equal(e.size, zip.length);
  assert.equal(e.icon, 'https://example.com/i.png');
  assert.throws(() => buildEntry(zip, { ...URLS, download: 'http://example.com/x.zip' }), /--download must be an https/);
  assert.throws(() => buildEntry(zip, { download: URLS.download }), /--homepage/);
  assert.throws(() => buildEntry(zip, { ...URLS, icon: 'nope' }), /--icon is not a valid URL/);
  assert.throws(() => buildEntry(Buffer.from('not a zip at all, just some bytes here'), URLS), /not a zip/);
});

test('readManifest finds package.json at the root or inside a single top-level folder', () => {
  const pkg = Buffer.from('{"name":"n"}');
  assert.equal(readManifest(zipFiles([['ext/package.json', pkg], ['ext/a.js', Buffer.from('x')]])).name, 'n');
  assert.throws(() => readManifest(zipFiles([['a/package.json', pkg], ['b/x', pkg]])), /package.json not found/);
  const stored = zipFiles([['package.json', pkg]]); stored.writeUInt16LE(99, 8); stored.writeUInt16LE(99, stored.length - 22 - 46 - 12 + 10);
  assert.throws(() => readManifest(stored), /compression method 99/);
});

test('upsert replaces the entry with the same id and keeps the list sorted', () => {
  const idx = upsert({ schema: 1, extensions: [{ id: 'b.x', version: '1.0.0' }, { id: 'c.x' }] }, { id: 'b.x', version: '2.0.0' });
  assert.deepEqual(idx.extensions.map((e) => [e.id, e.version]), [['b.x', '2.0.0'], ['c.x', undefined]]);
  assert.deepEqual(upsert(null, { id: 'a.a' }).extensions.map((e) => e.id), ['a.a']);
  assert.deepEqual(upsert(idx, { id: 'a.z' }).extensions.map((e) => e.id), ['a.z', 'b.x', 'c.x']);
});

test('the CLI packs, writes the index and reports errors with a non-zero exit', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'mkt-cli-'));
  const out = path.join(dir, 'w.zip'); const index = path.join(dir, 'index.json');
  execFileSync(process.execPath, [script, '--pack', path.join(samples, 'word-count-plus'), '--out', out, '--index', index, '--download', URLS.download, '--homepage', URLS.homepage], { stdio: 'pipe' });
  const written = JSON.parse(fs.readFileSync(index, 'utf8'));
  assert.equal(written.extensions[0].sha256, crypto.createHash('sha256').update(fs.readFileSync(out)).digest('hex'));
  const printed = JSON.parse(execFileSync(process.execPath, [script, out, '--download', URLS.download, '--homepage', URLS.homepage], { encoding: 'utf8' }));
  assert.deepEqual(printed, written.extensions[0]);
  assert.throws(() => execFileSync(process.execPath, [script, out, '--download'], { stdio: 'pipe' }), (e) => e.status === 1 && /needs a value/.test(e.stderr));
  assert.throws(() => execFileSync(process.execPath, [script, '--pack', samples], { stdio: 'pipe' }), (e) => /--out/.test(e.stderr));
});

test('the published example index matches its zips and its JSON Schema', (t) => {
  const index = JSON.parse(fs.readFileSync(path.join(market, 'index.example.json'), 'utf8'));
  for (const e of index.extensions) {
    const zip = fs.readFileSync(path.join(market, 'dist', e.download.split('/').pop()));
    assert.equal(e.size, zip.length);
    assert.equal(e.sha256, crypto.createHash('sha256').update(zip).digest('hex'));
    const folder = e.id.split('.')[1];
    assert.deepEqual(zip, packFolder(path.join(samples, folder)), `${folder}: dist zip is up to date with the sample`);
  }
  let Ajv2020;
  try { Ajv2020 = createRequire(import.meta.url)('ajv/dist/2020'); } catch { t.skip('ajv is not installed'); return; }
  const validate = new Ajv2020({ strict: false }).compile(JSON.parse(fs.readFileSync(path.join(market, 'index.schema.json'), 'utf8')));
  assert.ok(validate(index), JSON.stringify(validate.errors));
  const bad = structuredClone(index); bad.extensions[0].download = 'http://example.com/x.zip'; bad.extensions[1].size = 0;
  assert.equal(validate(bad), false);
});
