// Integration tests: indexer engine (Find in Files, Java index, Large File Viewer) on real files.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import * as E from '../../src/indexer/engine.mjs';

const root = fs.mkdtempSync(path.join(os.tmpdir(), 'es-idx-'));
const w = (rel, data) => { const p = path.join(root, rel); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, data); return p; };
w('.gitignore', 'ignored/\n*.tmp\n');
w('src/A.java', 'package p;\nimport q.B;\npublic class A {\n  B b;\n  void run() { b.go(); }\n}\n');
w('src/q/B.java', 'package q;\npublic class B {\n  public void go() {}\n}\n');
w('ignored/C.java', 'package z;\nclass C { }\n');
w('notes.tmp', 'TODO hidden');
w('docs/readme.md', 'TODO one\nnothing\nTODO two TODO three\n');
w('docs/utf16.txt', Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from('TODO in utf16\n', 'utf16le')]));
w('bin/data.bin', Buffer.from([0x54, 0x4f, 0x44, 0x4f, 0, 0, 1]));
w('node_modules/x/TODO.js', 'TODO');
const run = (fn, ...args) => new Promise((resolve) => { const msgs = []; E.setSender((m) => { msgs.push(m); if (['done', 'error', 'lines'].includes(m.type)) resolve(msgs); }); fn(...args); });

test('walk honours exclude names, .gitignore, include/exclude globs', async () => {
  const all = []; for await (const f of E.walk(root, { exclude: ['node_modules'], useGitignore: true })) all.push(path.relative(root, f).split(path.sep).join('/'));
  assert.ok(all.includes('src/A.java') && all.includes('docs/readme.md'));
  assert.ok(!all.some((f) => f.startsWith('ignored/') || f.endsWith('.tmp') || f.startsWith('node_modules/')), all.join());
  const java = []; for await (const f of E.walk(root, { include: ['*.java'], useGitignore: false })) java.push(path.basename(f));
  assert.deepEqual(java.sort(), ['A.java', 'B.java', 'C.java']);
  const noDocs = []; for await (const f of E.walk(root, { excludeGlobs: ['docs/**'], exclude: ['node_modules'] })) noDocs.push(f);
  assert.ok(!noDocs.some((f) => f.includes(`${path.sep}docs${path.sep}`)));
});
test('search: counts all matches per line, decodes UTF-16, skips binary/ignored, whole word & case', async () => {
  const msgs = await run(E.search, 1, { query: 'TODO', folders: [root], exclude: ['node_modules'], useGitignore: true, matchCase: true });
  const done = msgs.find((m) => m.type === 'done'); const files = msgs.filter((m) => m.type === 'batch').flatMap((m) => m.results);
  const byName = Object.fromEntries(files.map((f) => [path.basename(f.file), f.matches]));
  assert.equal(byName['readme.md'].length, 3); assert.equal(byName['utf16.txt'].length, 1);
  assert.equal(byName['data.bin'], undefined); assert.equal(byName['notes.tmp'], undefined);
  assert.equal(done.count, 4);
  assert.deepEqual(byName['readme.md'].map((m) => [m.line, m.column]), [[1, 1], [3, 1], [3, 10]]);
  const ci = await run(E.search, 2, { query: 'todo', folders: [root], exclude: ['node_modules'], matchCase: false });
  assert.equal(ci.find((m) => m.type === 'done').count, 4);
  const ww = await run(E.search, 3, { query: 'TOD', folders: [root], exclude: ['node_modules'], wholeWord: true, matchCase: true });
  assert.equal(ww.find((m) => m.type === 'done').count, 0);
});
test('search: regex, max results truncation, env var expansion, cancellation, bad regex reports error', async () => {
  const re = await run(E.search, 4, { query: 'TODO (one|two)', isRegex: true, folders: [root], exclude: ['node_modules'] });
  assert.equal(re.find((m) => m.type === 'done').count, 2);
  const lim = await run(E.search, 5, { query: 'TODO', folders: [root], exclude: ['node_modules'], maxResults: 2 });
  const d = lim.find((m) => m.type === 'done'); assert.equal(d.count, 2); assert.equal(d.truncated, true);
  process.env.ES_TEST_ROOT = root;
  const env = await run(E.search, 6, { query: 'TODO', folders: [process.platform === 'win32' ? '%ES_TEST_ROOT%' : '$ES_TEST_ROOT'], exclude: ['node_modules'] });
  assert.equal(env.find((m) => m.type === 'done').count, 4);
  E.cancelled.add(7); const c = await run(E.search, 7, { query: 'TODO', folders: [root] }); assert.equal(c.find((m) => m.type === 'done').cancelled, true);
  const bad = await run(E.search, 8, { query: '(', isRegex: true, folders: [root] }); assert.equal(bad.at(-1).type, 'error');
  assert.equal(E.expandEnv('~').length > 1, true);
});
test('java index: build, cache reuse, resolve across files, update and remove', async () => {
  const cache = path.join(root, 'java-cache.json');
  const m1 = await run(E.indexJava, 10, { root, exclude: ['ignored'], cacheFile: cache });
  assert.equal(m1.at(-1).files, 2);
  await new Promise((r) => setTimeout(r, 2300)); assert.ok(fs.existsSync(cache), 'cache written');
  const m2 = await run(E.indexJava, 11, { root, exclude: ['ignored'], cacheFile: cache }); assert.equal(m2.at(-1).files, 2);
  const A = path.join(root, 'src/A.java'); const src = fs.readFileSync(A, 'utf8');
  const r = E.javaResolve({ file: A, src, word: 'go', qualifier: 'b', offset: src.indexOf('go()') });
  assert.equal(path.basename(r[0].file), 'B.java'); assert.equal(r[0].line, 3);
  E.javaUpdate(path.join(root, 'src/q/B.java'), 'package q;\npublic class B {\n\n  public void go() {}\n}\n');
  assert.equal(E.javaResolve({ file: A, src, word: 'go', qualifier: 'b', offset: 0 })[0].line, 4, 'unsaved buffer update reflected');
  E.javaUpdate(path.join(root, 'src/q/B.java'), null);
  assert.equal(E.javaResolve({ file: A, src, word: 'B', qualifier: null, offset: 0 }).length, 0);
});
test('large file: open, background index, exact lines, estimated lines before index, search, close', async () => {
  const lines = []; for (let i = 1; i <= 30000; i++) lines.push(`line ${i}${i === 25000 ? ' NEEDLE' : ''}`);
  const f = w('big.log', lines.join('\r\n') + '\r\n');
  const msgs = []; let resolveIdx; const indexed = new Promise((r) => { resolveIdx = r; });
  E.setSender((m) => { msgs.push(m); if (m.type === 'indexed') resolveIdx(m); });
  await E.largeOpen(20, { file: f });
  const opened = msgs.find((m) => m.type === 'opened'); assert.ok(opened.estimatedLines > 20000); assert.equal(opened.encoding, 'utf8');
  const idx = await indexed; assert.equal(idx.lines, 30001);
  const got = await run(E.largeLines, 21, { doc: 20, start: 24999, count: 3 });
  assert.deepEqual(got.at(-1).lines, ['line 24999', 'line 25000 NEEDLE', 'line 25001'], 'CR stripped, exact after index');
  const first = await run(E.largeLines, 22, { doc: 20, start: 1, count: 2 }); assert.deepEqual(first.at(-1).lines, ['line 1', 'line 2']);
  const s = await run(E.largeSearch, 23, { doc: 20, query: 'needle', isRegex: false, matchCase: false });
  assert.deepEqual(s.at(-1).hits.map((h) => h.line), [25000]);
  const closed = await run(E.largeLines, 24, { doc: 999, start: 1, count: 1 }); assert.equal(closed.at(-1).type, 'error');
  await E.largeClose(20); await E.largeClose(20); assert.equal(E.large.has(20), false);
});
