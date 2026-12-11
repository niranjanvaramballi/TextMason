// Workspace trust: only the main-process dialog grants trust; identity is real path + device/inode.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createTrust, setTrust, getTrust, trustDialog, trustFileFor } from '../src/main/trust.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-trust-'));
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));

test('request asks once, persists, covers subfolders, revoke removes', async () => {
  const repo = path.join(tmp, 'repo'); fs.mkdirSync(path.join(repo, 'sub'), { recursive: true });
  let asked = 0; let answer = false; const file = path.join(tmp, 'trust.json');
  const t = createTrust({ file, showDialog: async ({ folder, reason }) => { asked++; assert.ok(folder.endsWith('repo')); assert.equal(reason, 'run x'); return answer; } });
  assert.equal(await t.request(repo, 'run x'), false); assert.equal(await t.isTrusted(repo), false);
  answer = true; assert.equal(await t.request(repo, 'run x'), true); assert.equal(await t.request(repo, 'run x'), true); assert.equal(asked, 2);
  assert.ok(await t.isTrusted(path.join(repo, 'sub')));
  const again = createTrust({ file, showDialog: async () => { throw new Error('should not ask'); } });
  assert.ok(await again.isTrusted(repo)); assert.equal((await again.list()).length, 1);
  assert.ok(await again.revoke(repo)); assert.equal(await again.isTrusted(repo), false); assert.equal(await again.revoke(path.join(tmp, 'nope')), false);
});

test('a deleted and re-created folder is not trusted; symlinks resolve; files and missing paths are refused', async () => {
  const repo = path.join(tmp, 'gone'); fs.mkdirSync(repo);
  const t = createTrust({ file: path.join(tmp, 't2.json'), showDialog: async () => true });
  await t.request(repo, '');
  fs.symlinkSync(repo, path.join(tmp, 'alias')); assert.ok(await t.isTrusted(path.join(tmp, 'alias')));
  const old = await t.identify(repo);
  fs.rmSync(repo, { recursive: true }); await new Promise((r) => setTimeout(r, 20)); fs.mkdirSync(repo);
  const now = await t.identify(repo); const same = ['dev', 'ino', 'born'].every((k) => old[k] === now[k]);
  assert.equal(await t.isTrusted(repo), same); // re-created: untrusted unless the OS gives it the same identity
  fs.writeFileSync(path.join(tmp, 'f'), 'x'); assert.equal(await t.request(path.join(tmp, 'f'), ''), false);
  assert.equal(await t.isTrusted(''), false); assert.equal(await t.isTrusted(42), false); assert.equal(await t.request(path.join(tmp, 'missing'), ''), false);
});

test('a corrupt trust file is set aside, not silently trusted or overwritten', async () => {
  const file = path.join(tmp, 'bad.json'); fs.writeFileSync(file, '{not json');
  const t = createTrust({ file, showDialog: async () => true, now: () => 7 });
  assert.deepEqual(await t.list(), []); assert.ok(fs.existsSync(`${file}.corrupt-7`));
  fs.writeFileSync(path.join(tmp, 'arr.json'), '{"folders":5}'); assert.deepEqual(await createTrust({ file: path.join(tmp, 'arr.json'), showDialog: async () => true }).list(), []);
});

test('singleton, dialog wording and file name', async () => {
  assert.throws(() => getTrust(), /not initialised/);
  const t = createTrust({ file: path.join(tmp, 's.json'), showDialog: async () => false }); setTrust(t); assert.equal(getTrust(), t);
  let opts; const ask = trustDialog({ showMessageBox: async (_w, o) => { opts = o; return { response: 0 }; } }, () => null);
  assert.equal(await ask({ folder: '/x/proj', reason: 'Run adapter ./a.sh' }), true);
  assert.match(opts.message, /"proj"/); assert.match(opts.detail, /Run adapter/); assert.equal(opts.cancelId, 1);
  assert.equal(await trustDialog({ showMessageBox: async () => ({ response: 1 }) })({ folder: '/', reason: '' }), false);
  assert.equal(trustFileFor('/u'), path.join('/u', 'workspace-trust.json'));
});
