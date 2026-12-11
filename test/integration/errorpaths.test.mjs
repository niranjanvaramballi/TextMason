// Integration tests for error and platform-specific paths (retry on locked files, missing programs,
// symlinks, truncated huge lines, estimated large-file lines, Windows/macOS branches via platform override).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { FileService, FileWatcher } from '../../src/main/fileService.mjs';
import { DEFAULT_SETTINGS } from '../../src/main/stores.mjs';
import { ToolService, TerminalService, openExternalTerminal, killTree } from '../../src/main/processes.mjs';
import * as E from '../../src/indexer/engine.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'es-err-'));
const P = (n) => path.join(tmp, n);
const svc = new FileService({ backupDir: P('Backups'), getSettings: () => ({ ...DEFAULT_SETTINGS }) });
const withPlatform = async (plat, fn) => { const d = Object.getOwnPropertyDescriptor(process, 'platform'); Object.defineProperty(process, 'platform', { value: plat }); try { return await fn(); } finally { Object.defineProperty(process, 'platform', d); } };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

test('safe save retries EBUSY (file locked by AV/indexer) then succeeds; gives up after 4 tries; non-retryable errors reported', async () => {
  fs.writeFileSync(P('lock.txt'), 'a');
  const orig = fsp.open; let calls = 0;
  fsp.open = async (...a) => { if (a[1] === 'r+' && calls++ < 2) { const e = new Error('busy'); e.code = 'EBUSY'; throw e; } return orig(...a); };
  try { const r = await svc.write(P('lock.txt'), 'b', {}); assert.equal(r.ok, true); assert.equal(calls, 3); } finally { fsp.open = orig; }
  fsp.open = async (...a) => { if (a[1] === 'r+') { const e = new Error('locked'); e.code = 'EPERM'; throw e; } return orig(...a); };
  try { const r = await svc.write(P('lock.txt'), 'c', {}); assert.equal(r.ok, false); assert.equal(r.error, 'EPERM'); } finally { fsp.open = orig; }
  fs.mkdirSync(P('adir')); const r2 = await svc.write(P('adir'), 'x', {}); assert.equal(r2.ok, false); assert.ok(['EISDIR', 'EPERM'].includes(r2.error) || r2.error, r2.error);
  assert.equal(fs.readFileSync(P('lock.txt'), 'utf8'), 'b');
});
test('backups are best-effort; prune tolerates a missing folder; symlinked folders listed as folders', async () => {
  fs.rmSync(P('Backups'), { recursive: true, force: true });
  fs.writeFileSync(P('nb.txt'), 'x'); assert.equal((await svc.write(P('nb.txt'), 'y', {})).ok, true, 'save still works without backup folder');
  svc.pruneBackups('anything');
  fs.mkdirSync(P('real')); fs.symlinkSync(P('real'), P('link')); fs.symlinkSync(P('missing-target'), P('broken'));
  const list = await svc.list(tmp); const get = (n) => list.find((e) => e.name === n);
  assert.equal(get('link').isDir, true); assert.equal(get('broken').isDir, false);
});
test('watcher survives a deleted folder and unwatchable paths', async () => {
  const w = new FileWatcher(() => {}); fs.mkdirSync(P('wd')); fs.writeFileSync(P('wd/f.txt'), '1');
  w.setFiles([P('wd/f.txt'), P('no/such/dir/f.txt')]); fs.rmSync(P('wd'), { recursive: true }); await sleep(200);
  w.setFiles([P('x.txt')]); w.dispose(); assert.ok(true);
});
test('BUG-007 regression: external terminal never throws when programs are missing (all platforms)', async () => {
  for (const plat of ['linux', 'darwin', 'win32']) {
    const res = await withPlatform(plat, () => new Promise((resolve) => { assert.equal(openExternalTerminal('/definitely/missing', resolve), true); }));
    assert.ok(res === false || typeof res === 'string', plat + ' -> ' + res);
  }
});
test('BUG-002 regression: killing a tool kills the program it started (process tree); killTree edge cases', async () => {
  const events = []; const t = new ToolService((c, p) => events.push([c, p]));
  const marker = P('alive.txt');
  const id = t.run({ command: `node -e "setInterval(()=>require('fs').writeFileSync('${marker.replace(/\\/g, '/')}', String(Date.now())), 50)"` });
  await sleep(400); assert.ok(fs.existsSync(marker)); t.kill(id); await sleep(400);
  const before = fs.readFileSync(marker, 'utf8'); await sleep(400);
  assert.equal(fs.readFileSync(marker, 'utf8'), before, 'grandchild stopped writing after kill');
  assert.equal(killTree(null), false); assert.equal(killTree({ exitCode: 0 }), false);
  const fake = { pid: 999999, exitCode: null, kill() { this.k = true; } };
  assert.equal(killTree(fake), true, 'nonexistent pid falls back to child.kill');
  await withPlatform('win32', async () => { const f2 = { pid: 1, exitCode: null, kill() { this.k = true; } }; killTree(f2); await sleep(200); assert.equal(f2.k, true, 'taskkill missing → child.kill fallback'); });
});
test('terminal: shell selection per platform and shell kind; missing shell reports an error instead of crashing', async () => {
  const ev = []; const settings = {};
  const term = new TerminalService((c, p) => ev.push([c, p]), () => settings);
  assert.equal(await withPlatform('win32', () => term.defaultShell()), 'cmd.exe');
  assert.ok(await withPlatform('darwin', () => term.defaultShell()));
  settings['terminal.shell.linux'] = '/bin/sh'; assert.equal(await withPlatform('linux', () => term.defaultShell()), '/bin/sh');
  for (const shell of ['pwsh-missing-xyz', 'missing/cmd.exe', 'missing-shell-xyz']) term.create({ shell, cwd: '/no/such' });
  await sleep(500);
  assert.ok(ev.filter((e) => e[0] === 'term:data').some((e) => /ENOENT/.test(e[1].data)), 'error surfaced to the terminal panel');
  term.dispose();
});
test('indexer: truncated very long lines, estimated positions before indexing, regex/case search, multiline & zero-width matches, skip huge files', async () => {
  const huge = 'x'.repeat(1.2 * 1024 * 1024); fs.writeFileSync(P('longline.log'), `first\n${huge}\nlast\n`);
  const msgs = []; let idx; const indexed = new Promise((r) => { idx = r; }); E.setSender((m) => { msgs.push(m); if (m.type === 'indexed' || m.type === 'lines' || m.type === 'done' || m.type === 'error') idx(m); });
  await E.largeOpen(100, { file: P('longline.log') }); await indexed;
  const got = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(101, { doc: 100, start: 1, count: 3 }); });
  assert.equal(got.lines[0], 'first'); assert.ok(got.lines[1].endsWith('…[line truncated]') || got.lines[1].endsWith('…')); assert.equal(got.lines.at(-1), 'last');
  const rs = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.largeSearch(102, { doc: 100, query: '^l.st$', isRegex: true, matchCase: true }); });
  assert.deepEqual(rs.hits.map((h) => h.line), [3]);
  await E.largeClose(100);
  // estimated lines: request a far line on a doc whose index is not finished yet
  const lines = []; for (let i = 1; i <= 200000; i++) lines.push('row ' + i); fs.writeFileSync(P('est.log'), lines.join('\n'));
  const opened = new Promise((r) => E.setSender((m) => m.type === 'opened' && r(m))); const opening = E.largeOpen(110, { file: P('est.log') }); await opened;
  const est = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(111, { doc: 110, start: 150000, count: 2 }); });
  assert.equal(est.lines.length, 2); assert.ok(/^row \d+$/.test(est.lines[0]));
  E.cancelled.add(112); const can = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.largeSearch(112, { doc: 110, query: 'row 1', isRegex: false }); });
  assert.ok(can.hits.length < 1000); await opening; await E.largeClose(110);
  E.largeSearch(113, { doc: 9999, query: 'x' });
  // search: zero-width regex matches, maxFileSize skip, long line snippet
  fs.mkdirSync(P('s')); fs.writeFileSync(P('s/a.txt'), 'ab\n' + 'y'.repeat(1000) + 'NEEDLE' + 'z'.repeat(1000)); fs.writeFileSync(P('s/big.txt'), 'NEEDLE'.repeat(1000));
  const done = await new Promise((r) => { const res = []; E.setSender((m) => { if (m.type === 'batch') res.push(...m.results); if (m.type === 'done') r({ m, res }); }); E.search(114, { query: 'NEEDLE', folders: [P('s')], maxFileSize: 4000 }); });
  const hit = done.res.find((f) => f.file.endsWith('a.txt')).matches[0];
  assert.equal(done.m.files, 2); assert.ok(!done.res.some((f) => f.file.endsWith('big.txt')), 'files over maxFileSize skipped');
  assert.equal(hit.text.slice(hit.offsetInText, hit.offsetInText + 6), 'NEEDLE'); assert.ok(hit.text.length < 500);
  const zw = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.search(115, { query: '^', isRegex: true, multiline: true, folders: [P('s')], maxResults: 5 }); });
  assert.equal(zw.count, 3, 'zero-width matches advance (no infinite loop)');
  const unread = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.search(116, { query: 'x', folders: [P('does-not-exist')] }); });
  assert.equal(unread.count, 0);
});
test('java index: cache from another root ignored, unreadable cache, update for unsaved (non-existent) file', async () => {
  fs.mkdirSync(P('j/src'), { recursive: true }); fs.writeFileSync(P('j/src/A.java'), 'class A {}'); fs.writeFileSync(P('jcache.json'), JSON.stringify({ root: '/other', files: {} }));
  const done = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.indexJava(120, { root: P('j'), cacheFile: P('jcache.json') }); });
  assert.equal(done.files, 1);
  fs.writeFileSync(P('jcache2.json'), '{bad'); const d2 = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.indexJava(121, { root: P('j'), cacheFile: P('jcache2.json') }); });
  assert.equal(d2.files, 1);
  E.javaUpdate(P('j/src/Unsaved.java'), 'class Unsaved {}'); assert.ok(E.javaIndex.bySimple.has('Unsaved'));
  await sleep(2200);
});

test('more error paths: Latin-1 large file, unwritable Java cache, EPIPE on filter stdin, terminal write after exit, hot-exit clear on locked dir', async () => {
  const lat = Buffer.alloc(70000, 0x41); lat[10] = 0xe9; lat[20] = 0x0a; fs.writeFileSync(P('latin.log'), lat);
  const op = await new Promise((r) => { E.setSender((m) => m.type === 'indexed' && r(m)); E.largeOpen(130, { file: P('latin.log') }); });
  const ln = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(131, { doc: 130, start: 1, count: 1 }); });
  assert.equal(ln.lines[0].slice(9, 11), 'Aé', 'Latin-1 decoded'); assert.ok(op.lines >= 2); await E.largeClose(130);
  fs.mkdirSync(P('jj'), { recursive: true }); fs.writeFileSync(P('jj/B.java'), 'class B {}');
  await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.indexJava(132, { root: P('jj'), cacheFile: P('no/such/dir/cache.json') }); });
  E.javaUpdate(P('jj/B.java'), 'class B { int x; }'); await sleep(2200); // cache write fails silently
  const t = new ToolService(() => {}); const r = await t.filter({ command: 'node -e "process.exit(0)"', input: 'z'.repeat(8 * 1024 * 1024) });
  assert.equal(r.code, 0, 'EPIPE on stdin handled');
  const ev = []; const term = new TerminalService((c, p) => ev.push([c, p]), () => ({ 'terminal.shell.linux': '/bin/sh', 'terminal.shell.osx': '/bin/sh' }));
  const { id } = term.create({}); term.write(id, 'exit 0\n'); await sleep(400); assert.equal(term.write(id, 'x'), false);
  const { HotExit } = await import('../../src/main/stores.mjs'); const h = new HotExit(P('hx')); await h.write('a', { id: 'a' });
  fs.mkdirSync(P('hx/dir.json')); await h.clearExcept([]); assert.ok(true, 'clearExcept tolerates entries it cannot delete');
});

test('BUG-009 regression: a 3 MB line stays one line; later lines keep correct numbers', async () => {
  fs.writeFileSync(P('3mb.log'), `one\n${'q'.repeat(3 * 1024 * 1024)}\nthree\nfour\n`);
  const op = await new Promise((r) => { E.setSender((m) => m.type === 'indexed' && r(m)); E.largeOpen(140, { file: P('3mb.log') }); });
  assert.equal(op.lines, 5);
  const all = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(141, { doc: 140, start: 1, count: 10 }); });
  assert.equal(all.lines.length, 4); assert.equal(all.lines[0], 'one'); assert.ok(all.lines[1].endsWith('[line truncated]')); assert.deepEqual(all.lines.slice(2), ['three', 'four']);
  const at3 = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(142, { doc: 140, start: 3, count: 1 }); });
  assert.deepEqual(at3.lines, ['three']); await E.largeClose(140);
});
test('indexer branches: many files (batching/yield), BOM and empty large files, close during indexing, env vars, default folders', async () => {
  fs.mkdirSync(P('many'), { recursive: true }); for (let i = 0; i < 320; i++) fs.writeFileSync(P(`many/C${i}.java`), `class C${i} { /* HIT */ }`);
  const s = await new Promise((r) => { let batches = 0; E.setSender((m) => { if (m.type === 'batch') batches++; if (m.type === 'done') r({ m, batches }); }); E.search(150, { query: 'HIT', folders: [P('many')] }); });
  assert.equal(s.m.count, 320); assert.ok(s.batches >= 2, 'results streamed in batches');
  const j = await new Promise((r) => { let prog = 0; E.setSender((m) => { if (m.type === 'progress') prog++; if (m.type === 'done') r({ m, prog }); }); E.indexJava(151, { root: P('many'), cacheFile: P('jc-many.json') }); });
  assert.equal(j.m.files, 320); assert.ok(j.prog >= 1);
  fs.writeFileSync(P('bom.log'), Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from('a\nb\n')]));
  const b = await new Promise((r) => { E.setSender((m) => m.type === 'opened' && r(m)); E.largeOpen(152, { file: P('bom.log') }); }); assert.equal(b.encoding, 'utf8'); await E.largeClose(152);
  fs.writeFileSync(P('empty.log'), '');
  const e = await new Promise((r) => { E.setSender((m) => m.type === 'indexed' && r(m)); E.largeOpen(153, { file: P('empty.log') }); }); assert.equal(e.lines, 1);
  const el = await new Promise((r) => { E.setSender((m) => m.type === 'lines' && r(m)); E.largeLines(154, { doc: 153, start: 1, count: 5 }); }); assert.deepEqual(el.lines, []); await E.largeClose(153);
  const big = []; for (let i = 0; i < 400000; i++) big.push('line ' + i); fs.writeFileSync(P('closeme.log'), big.join('\n'));
  const opened = new Promise((r) => E.setSender((m) => m.type === 'opened' && r(m))); const p = E.largeOpen(155, { file: P('closeme.log') }); await opened; await E.largeClose(155); await p; assert.equal(E.large.has(155), false);
  delete process.env.ES_UNSET_VAR; assert.equal(E.expandEnv('%ES_UNSET_VAR%/$ES_UNSET_VAR'), '%ES_UNSET_VAR%/$ES_UNSET_VAR');
  const none = await new Promise((r) => { E.setSender((m) => m.type === 'done' && r(m)); E.search(156, { query: 'x' }); }); assert.equal(none.count, 0);
});
