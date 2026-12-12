// Integration tests: Git service against a real repository, folder and binary comparison on disk (FR-GIT, FR-DIFF-024..026).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { createGit } from '../../src/main/git.mjs';
import { listTree, hashFile, compareFolders, compareBinary } from '../../src/main/folderCompare.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'es-git-'));
const repo = path.join(tmp, 'repo');
const sh = (...a) => execFileSync('git', a, { cwd: repo, stdio: 'pipe' }).toString();
const w = (f, t) => { fs.mkdirSync(path.dirname(path.join(repo, f)), { recursive: true }); fs.writeFileSync(path.join(repo, f), t); };
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const trustAll = { isTrusted: async () => true, request: async () => true }; // staging runs repository filters, so it needs workspace trust

test('FR-GIT-001..008 against a real repository with a merge conflict', async () => {
  fs.mkdirSync(repo); sh('init', '-q', '-b', 'main'); sh('config', 'user.email', 't@t'); sh('config', 'user.name', 'T');
  const git = createGit({ trust: trustAll });
  assert.deepEqual(await git.log(repo), []); // no commits yet
  w('App.java', 'class App {\n  int a = 1;\n}\n'); w('dir/b.txt', 'b\n'); sh('add', '.'); sh('commit', '-qm', 'init');
  sh('checkout', '-qb', 'feature'); w('App.java', 'class App {\n  int a = 10;\n}\n'); w('dir/c.txt', 'c\n'); sh('add', '.'); sh('commit', '-qm', 'feature work');
  sh('checkout', '-q', 'main'); w('App.java', 'class App {\n  int a = 100;\n}\n'); sh('commit', '-qam', 'main work');

  assert.equal(await git.root(path.join(repo, 'dir')), fs.realpathSync(repo));
  assert.equal(await git.root(tmp), null);
  assert.equal(await git.root(path.join(repo, 'App.java')), fs.realpathSync(repo)); // file path -> its repository
  assert.equal(await git.root(path.join(tmp, 'missing')), null);
  fs.symlinkSync(repo, path.join(tmp, 'link'));
  assert.match(await git.show(repo, 'HEAD', path.join(tmp, 'link', 'App.java')), /a = 100/); // symlinked path to the repo is inside

  await assert.rejects(createGit({ bin: 'git-does-not-exist' }).root(repo), (e) => e.code === 'ENOGIT' && /Git was not found/.test(e.message));

  const log = await git.log(repo, path.join(repo, 'App.java'), 0); assert.deepEqual(log.map((c) => c.subject), ['main work', 'init']);
  assert.equal((await git.log(repo)).length, 2);
  const br = await git.branches(repo); assert.deepEqual(br.map((b) => b.name + (b.current ? '*' : '')).sort(), ['feature', 'main*']);
  const names = await git.diffNames(repo, 'main', 'feature'); assert.deepEqual(names.map((n) => n.status + ':' + n.path), ['M:App.java', 'A:dir/c.txt']);
  assert.equal(await git.show(repo, 'HEAD', path.join(repo, 'App.java')), 'class App {\n  int a = 100;\n}\n');
  assert.equal(await git.show(repo, 'HEAD', path.join(repo, 'missing.txt')), null);
  await assert.rejects(git.show(repo, '--output=/tmp/x', path.join(repo, 'App.java')), /Invalid revision/);
  await assert.rejects(git.show(repo, 'HEAD', path.join(tmp, 'outside.txt')), /outside the repository/);
  await assert.rejects(git.diffNames(repo, 'main', 'no-such-branch'), /./);

  // pathspecs are literal: a glob-looking name is a file name, not a pattern (review finding)
  w('..odd.txt', 'o\n'); w('x1.txt', '1\n');
  await git.stage(repo, [':(glob)*.txt']).catch(() => {}); assert.ok((await git.status(repo)).files.every((f) => !f.staged));
  await git.stage(repo, ['..odd.txt']); assert.ok((await git.status(repo)).files.find((f) => f.path === '..odd.txt').staged);
  await git.unstage(repo, ['..odd.txt']); fs.rmSync(path.join(repo, '..odd.txt')); fs.rmSync(path.join(repo, 'x1.txt'));
  // binary and missing blobs
  fs.writeFileSync(path.join(repo, 'bin.dat'), Buffer.from([1, 0, 2])); sh('add', 'bin.dat'); sh('commit', '-qm', 'bin');
  await assert.rejects(git.show(repo, 'HEAD', path.join(repo, 'bin.dat')), /Binary file/);
  sh('rm', '-q', 'bin.dat'); sh('commit', '-qm', 'rm bin');
  // staging
  w('new.txt', 'n\n'); w('dir/b.txt', 'b2\n');
  let st = await git.status(repo); assert.equal(st.branch, 'main');
  assert.deepEqual(st.files.map((f) => f.path + (f.untracked ? '?' : f.staged ? '+' : '')).sort(), ['dir/b.txt', 'new.txt?']);
  await git.stage(repo, [path.join(repo, 'new.txt'), 'dir/b.txt']); st = await git.status(repo);
  assert.ok(st.files.every((f) => f.staged));
  assert.equal(await git.show(repo, null, 'dir/b.txt', 0), 'b2\n');
  await git.unstage(repo, ['new.txt', 'dir/b.txt']); st = await git.status(repo); assert.ok(st.files.every((f) => !f.staged));
  assert.equal(await git.stage(repo, []), true); assert.equal(await git.unstage(repo, []), true);
  sh('checkout', '-q', '--', 'dir/b.txt'); fs.rmSync(path.join(repo, 'new.txt'));

  // merge conflict -> index stages (FR-GIT-007)
  try { sh('merge', 'feature'); } catch { /* conflict expected */ }
  st = await git.status(repo); assert.ok(st.files.find((f) => f.path === 'App.java').conflict);
  assert.match(await git.show(repo, null, 'App.java', 1), /a = 1;/);
  assert.match(await git.show(repo, null, 'App.java', 2), /a = 100;/);
  assert.match(await git.show(repo, null, 'App.java', 3), /a = 10;/);
  await assert.rejects(git.show(repo, null, 'App.java', 9), /Invalid merge stage/);
  assert.equal(await git.show(repo, null, 'App.java', 0), null); // conflicted file has no stage 0
});

test('unstage falls back to rm --cached in a repository without commits', async () => {
  const r2 = path.join(tmp, 'fresh'); fs.mkdirSync(r2); execFileSync('git', ['init', '-q', '-b', 'fresh'], { cwd: r2 });
  fs.writeFileSync(path.join(r2, 'x.txt'), 'x'); const git = createGit({ trust: trustAll });
  await git.stage(r2, ['x.txt']); assert.ok((await git.status(r2)).files[0].staged);
  await git.unstage(r2, ['x.txt']); assert.ok((await git.status(r2)).files[0].untracked);
  assert.equal((await git.status(r2)).branch, 'fresh');
});

test('a repository config cannot run programs (core.fsmonitor, hooks)', async () => {
  const evil = path.join(tmp, 'evil'); fs.mkdirSync(evil); execFileSync('git', ['init', '-q'], { cwd: evil });
  const marker = path.join(tmp, 'PWNED');
  execFileSync('git', ['config', 'core.fsmonitor', `touch "${marker}"; true`], { cwd: evil });
  fs.writeFileSync(path.join(evil, 'f'), 'x');
  await createGit().status(evil); await assert.rejects(createGit().stage(evil, ['f']), /untrusted/);
  assert.equal(fs.existsSync(marker), false);
});

test('git service error paths with an injected runner', async () => {
  const fake = (result) => createGit({ execFile: (bin, args, opts, cb) => { const r = result(args); if (r instanceof Error) cb(r, '', r.stderr ?? ''); else cb(null, r, ''); } });
  const err = (stderr, msg = 'failed') => Object.assign(new Error(msg), { stderr });
  await assert.rejects(fake(() => err('fatal: boom\nmore')).status('/r'), /fatal: boom/);
  await assert.rejects(fake(() => err('', 'spawn failed')).log('/r'), /spawn failed/);
  await assert.rejects(fake(() => err(undefined, '')).log('/r'), /git failed/);
  const st = await fake((a) => (a.includes('symbolic-ref') || a.includes('rev-parse') ? err('no head') : ' M a\0')).status('/r'); assert.equal(st.branch, '(no branch)');
  const det = await fake((a) => (a.includes('symbolic-ref') ? err('detached') : a.includes('rev-parse') ? 'abc1234\n' : '')).status('/r'); assert.equal(det.branch, '(detached abc1234)');
  await assert.rejects(fake(() => err('fatal: something else')).show('/r', 'HEAD', '/r/a'), /something else/);
  assert.equal(await fake(() => err("fatal: path 'a' exists on disk, but not in 'HEAD'")).show('/r', 'HEAD', '/r/a'), null);
  assert.equal(typeof (await fake(() => Buffer.from('hi')).show('/r', 'HEAD', '/r/a')), 'string');
  await assert.rejects(fake((a) => (a.includes('-s') ? '999999999\n' : '')).show('/r', 'HEAD', '/r/a'), /too large/);
  assert.deepEqual(await fake(() => err('fatal: your current branch does not have any commits yet')).log('/r'), []);
  await assert.rejects(fake(() => err('x')).unstage('/r', ['a']), /untrusted/);
  assert.deepEqual(await fake(() => '').log('/r', null, 'abc'), []);
});

test('FR-DIFF-024/025 folder compare: same, modified (same size), missing on each side, skipped folders', async () => {
  const L = path.join(tmp, 'L'); const R = path.join(tmp, 'R');
  for (const [f, t] of [['L/same.txt', 'same'], ['R/same.txt', 'same'], ['L/mod.txt', 'abc'], ['R/mod.txt', 'abd'], ['L/size.txt', 'a'], ['R/size.txt', 'aa'], ['L/sub/onlyL.txt', 'x'], ['R/sub/onlyR.txt', 'y'], ['L/.git/HEAD', 'x'], ['R/node_modules/m.js', 'y']]) {
    fs.mkdirSync(path.dirname(path.join(tmp, f)), { recursive: true }); fs.writeFileSync(path.join(tmp, f), t);
  }
  fs.symlinkSync(path.join(L, 'same.txt'), path.join(L, 'link.txt')); // symlinks are not compared
  const r = await compareFolders(L, R);
  assert.deepEqual(r.entries.map((e) => `${e.rel}:${e.status}`), ['mod.txt:modified', 'same.txt:same', 'size.txt:modified', 'sub/onlyL.txt:leftOnly', 'sub/onlyR.txt:rightOnly']);
  assert.deepEqual(r.counts, { same: 1, modified: 2, leftOnly: 1, rightOnly: 1 });
  await assert.rejects(listTree(path.join(tmp, 'nope')), /Not a folder/);
  await assert.rejects(compareFolders(path.join(tmp, 'nope'), R), /Not a folder/);
  await assert.rejects(listTree(L, { maxFiles: 3 }), /More than 3 files/);
  await assert.rejects(listTree(L, { maxFiles: 0 }), /More than 0 entries/);
  fs.mkdirSync(path.join(L, 'locked')); fs.chmodSync(path.join(L, 'locked'), 0); // unreadable subfolder is skipped
  assert.ok((await listTree(L)).has('same.txt')); fs.chmodSync(path.join(L, 'locked'), 0o755);
  const h = await hashFile(path.join(L, 'same.txt')); assert.match(h, /^[0-9a-f]{40}$/); assert.equal(h, await hashFile(path.join(R, 'same.txt')));
  await assert.rejects(hashFile(path.join(tmp, 'missing')), /ENOENT/);
});

test('FR-DIFF-026 binary compare in chunks with size difference and capped report', async () => {
  const a = path.join(tmp, 'a.bin'); const b = path.join(tmp, 'b.bin');
  fs.writeFileSync(a, Buffer.from([0, 1, 2, 3, 4, 5, 6, 7])); fs.writeFileSync(b, Buffer.from([0, 9, 2, 9, 4, 5, 6, 7, 8, 9]));
  const r = await compareBinary(a, b, { chunk: 3, maxDiffs: 1 });
  assert.deepEqual([r.equal, r.diffCount, r.sizeDifference, r.truncated, r.diffs[0].offset], [false, 2, 2, true, 1]);
  const same = await compareBinary(a, a); assert.equal(same.equal, true); assert.equal(same.diffs.length, 0);
  await assert.rejects(compareBinary(a, path.join(tmp, 'missing.bin')), /ENOENT/);
});
