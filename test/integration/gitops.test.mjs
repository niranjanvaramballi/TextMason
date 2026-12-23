// Integration tests: Git operations against real repositories and a local bare remote (FR-GIT ops).
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { createGit, gitMessage } from '../../src/main/git.mjs';
import { createAskpass } from '../../src/main/gitAskpass.mjs';

const tmp = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'tm-gitops-')));
test.after(() => fs.rmSync(tmp, { recursive: true, force: true }));
const ENV = { ...process.env, GIT_AUTHOR_NAME: 'T', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 'T', GIT_COMMITTER_EMAIL: 't@t', GIT_CONFIG_NOSYSTEM: '1', HOME: tmp, XDG_CONFIG_HOME: tmp };
Object.assign(process.env, { GIT_AUTHOR_NAME: 'T', GIT_AUTHOR_EMAIL: 't@t', GIT_COMMITTER_NAME: 'T', GIT_COMMITTER_EMAIL: 't@t', GIT_CONFIG_NOSYSTEM: '1', HOME: tmp, XDG_CONFIG_HOME: tmp });
fs.writeFileSync(path.join(tmp, '.gitconfig'), '[init]\n\tdefaultBranch = main\n[user]\n\tname = T\n\temail = t@t\n');
const sh = (cwd, ...a) => execFileSync('git', a, { cwd, stdio: 'pipe', env: ENV }).toString();
const w = (repo, f, t) => { fs.mkdirSync(path.dirname(path.join(repo, f)), { recursive: true }); fs.writeFileSync(path.join(repo, f), t); };
const r = (repo, f) => fs.readFileSync(path.join(repo, f), 'utf8');
const newRepo = (name) => { const d = path.join(tmp, name); fs.mkdirSync(d); sh(d, 'init', '-q', '-b', 'main'); return d; };
const events = [];
// stands in for the app's workspace trust service (src/main/trust.mjs)
const trusted = new Set(); const asked = [];
const trust = { isTrusted: async (d) => trusted.has(fs.realpathSync(d)), request: async (d, why) => { asked.push(why); return trusted.has(fs.realpathSync(d)); } };
const allow = (d) => trusted.add(fs.realpathSync(d));
const git = createGit({ trust, onProgress: (e) => events.push(e) });

test('trust gating: write operations, staging and blame need trust; reads do not', async () => {
  const repo = newRepo('trust'); w(repo, 'a.txt', 'a\n'); sh(repo, 'add', '.'); sh(repo, 'commit', '-qm', 'init');
  const marker = path.join(tmp, 'HOOK_RAN');
  w(repo, '.git/hooks/pre-commit', `#!/bin/sh\ntouch "${marker}"\n`); fs.chmodSync(path.join(repo, '.git/hooks/pre-commit'), 0o755);
  w(repo, 'a.txt', 'b\n');
  await assert.rejects(git.commit(repo, { message: 'x', all: true }), /\[untrusted\]/);
  await assert.rejects(git.stage(repo, ['a.txt']), /\[untrusted\]/);
  await assert.rejects(git.blame(repo, 'a.txt'), /\[untrusted\]/);
  await assert.rejects(git.discard(repo, ['a.txt']), /\[untrusted\]/);
  assert.match(asked.at(-1), /discard/);
  assert.equal((await git.status(repo)).files.length, 1); // reads work untrusted
  allow(repo);
  await git.commit(repo, { message: 'trusted commit', all: true });
  assert.ok(fs.existsSync(marker), 'hooks run in a trusted repository');
  await assert.rejects(createGit().commit(repo, { message: 'x', all: true }), /\[untrusted\]/); // no trust service: nothing is trusted
});

test('untrusted repository: filters, textconv, fsmonitor and submodules never run on reads', async () => {
  const repo = newRepo('evil-filters'); const mark = (n) => path.join(tmp, `EVIL_${n}`);
  w(repo, '.gitattributes', '* filter=ev diff=ev\n'); w(repo, 'f.txt', 'a\n'); sh(repo, 'add', '.'); sh(repo, 'commit', '-qm', 'init');
  for (const [k, n] of [['filter.ev.clean', 'CLEAN'], ['filter.ev.smudge', 'SMUDGE'], ['filter.ev.process', 'PROC'], ['diff.ev.textconv', 'TEXTCONV'], ['diff.ev.command', 'DIFFCMD'], ['core.fsmonitor', 'FSMON']]) sh(repo, 'config', k, `touch "${mark(n)}"; false`);
  w(repo, '.git/info/attributes', '* filter=ev\n');
  w(repo, 'f.txt', 'b\n'); w(repo, 'new.txt', 'n\n');
  const st = await git.status(repo); assert.deepEqual(st.files.map((f) => f.path).sort(), ['f.txt', 'new.txt']);
  await git.diffNames(repo, 'HEAD', 'HEAD'); await git.log(repo, 'f.txt'); await git.show(repo, 'HEAD', 'f.txt'); await git.graph(repo); await git.cleanPreview(repo); await git.stashList(repo); await git.branches(repo); await git.tags(repo);
  await assert.rejects(git.blame(repo, 'f.txt', 'x\n'), /untrusted/); await assert.rejects(git.stage(repo, ['f.txt']), /untrusted/);
  for (const n of ['CLEAN', 'SMUDGE', 'PROC', 'TEXTCONV', 'DIFFCMD', 'FSMON']) assert.equal(fs.existsSync(mark(n)), false, n);
  // a config key that cannot be overridden on the command line refuses the read instead
  sh(repo, 'config', 'filter.a=b.clean', 'x'); await assert.rejects(createGit({ trust }).status(repo), /can only be read after you trust it/);
});

test('commit: message guard, staged vs all, amend, sign-off', async () => {
  const repo = newRepo('commit'); allow(repo);
  w(repo, 'a.txt', 'a\n'); await git.stage(repo, ['a.txt']);
  await assert.rejects(git.commit(repo, { message: '  ' }), /commit message/);
  const c1 = await git.commit(repo, { message: 'first\n\nbody' }); assert.equal(c1.ok, true);
  assert.equal(sh(repo, 'log', '-1', '--format=%B').trim(), 'first\n\nbody');
  w(repo, 'a.txt', 'a2\n'); w(repo, 'new.txt', 'n\n');
  await git.commit(repo, { message: 'all', all: true, signoff: true });
  assert.match(sh(repo, 'log', '-1', '--format=%B'), /Signed-off-by: T <t@t>/);
  assert.equal(sh(repo, 'status', '--porcelain'), '');
  await git.commit(repo, { message: '', amend: true }); assert.equal(sh(repo, 'log', '-1', '--format=%s').trim(), 'all');
  await git.commit(repo, { message: 'reworded', amend: true }); assert.equal(sh(repo, 'log', '--format=%s').trim(), 'reworded\nfirst');
  await assert.rejects(git.commit(repo, { message: 'nothing' }), /nothing to commit|nothing added/);
  // writes to one repository are serialised: parallel commits do not collide on .git/index.lock
  w(repo, 'p1.txt', '1'); w(repo, 'p2.txt', '2');
  const both = await Promise.all([git.stage(repo, ['p1.txt']).then(() => git.commit(repo, { message: 'p1' })), git.stage(repo, ['p2.txt']), git.tagCreate(repo, 'par1'), git.tagCreate(repo, 'par2')]);
  assert.ok(both[0].ok); assert.equal((await git.tags(repo)).length, 2);
  assert.ok(events.some((e) => e.state === 'start' && e.title === 'Committing') && events.some((e) => e.state === 'end'));
});

test('remote sync: clone, publish with upstream, ahead/behind, fetch/pull (merge and rebase), push, force-with-lease, tags', async () => {
  const bare = path.join(tmp, 'remote.git'); fs.mkdirSync(bare); sh(bare, 'init', '-q', '--bare', '-b', 'main');
  const a = newRepo('a'); allow(a);
  await assert.rejects(git.push(a), /no remote/);
  await git.remoteAdd(a, 'origin', bare);
  assert.deepEqual((await git.remotes(a)).map((x) => [x.name, x.fetchUrl === bare, x.pushUrl === bare]), [['origin', true, true]]);
  w(a, 'f.txt', '1\n'); await git.commit(a, { message: 'c1', all: true });
  let st = await git.status(a); assert.deepEqual([st.upstream, st.ahead, st.behind], [null, 0, 0]);
  await git.push(a); // no upstream yet: publishes with -u
  st = await git.status(a); assert.deepEqual([st.upstream, st.ahead, st.behind, st.state], ['origin/main', 0, 0, null]);

  const b = await git.clone(bare, tmp, 'b'); assert.equal(b, path.join(tmp, 'b')); allow(b);
  await assert.rejects(git.clone(bare, tmp, 'b'), /not empty/);
  assert.equal(r(b, 'f.txt'), '1\n');
  w(b, 'g.txt', 'g\n'); await git.commit(b, { message: 'from b', all: true });
  assert.equal((await git.tracking(b)).ahead, 1);
  await git.push(b); assert.equal((await git.tracking(b)).ahead, 0);

  await git.fetch(a, { all: true, prune: true });
  st = await git.status(a); assert.deepEqual([st.ahead, st.behind], [0, 1]);
  w(a, 'h.txt', 'h\n'); await git.commit(a, { message: 'local a', all: true });
  st = await git.status(a); assert.deepEqual([st.ahead, st.behind], [1, 1]);
  const pr = await git.pull(a, { rebase: true }); assert.equal(pr.ok, true);
  assert.equal(sh(a, 'log', '--format=%s').trim(), 'local a\nfrom b\nc1'); // rebased: linear
  await git.push(a); st = await git.status(a); assert.deepEqual([st.ahead, st.behind], [0, 0]);
  await git.fetch(b, { remote: 'origin' }); await git.pull(b, { rebase: false }); assert.equal(r(b, 'h.txt'), 'h\n');

  // diverged: plain push is rejected, force-with-lease succeeds
  await git.commit(b, { message: 'amended on b', amend: true });
  await assert.rejects(git.push(b), /rejected|non-fast-forward|fetch first/i);
  await git.push(b, { force: true }); assert.equal(sh(bare, 'log', '-1', '--format=%s', 'main').trim(), 'amended on b');

  // new branch publish
  await git.branchCreate(b, 'feature/x'); w(b, 'x.txt', 'x\n'); await git.commit(b, { message: 'x', all: true });
  assert.equal((await git.tracking(b)).upstream, null);
  await git.push(b, { setUpstream: true, remote: 'origin' }); assert.equal((await git.tracking(b)).upstream, 'origin/feature/x');

  // tags: lightweight, annotated, push, delete
  await git.tagCreate(b, 'v1'); await git.tagCreate(b, 'v2', 'HEAD~1', 'release two');
  assert.deepEqual((await git.tags(b)).map((t) => [t.name, t.annotated, t.subject]).sort(), [['v1', false, ''], ['v2', true, 'release two']]);
  await git.tagPush(b, 'v2'); assert.match(sh(bare, 'tag'), /v2/);
  await git.tagDelete(b, 'v1'); assert.deepEqual((await git.tags(b)).map((t) => t.name), ['v2']);

  // checkout a remote-tracking branch creates a local tracking branch
  await git.fetch(a); await git.checkout(a, 'origin/feature/x');
  assert.equal((await git.status(a)).branch, 'feature/x'); assert.equal((await git.tracking(a)).upstream, 'origin/feature/x');
  await git.checkout(a, 'main'); await git.checkout(a, 'origin/feature/x'); assert.equal((await git.status(a)).branch, 'feature/x');
  await git.checkout(a, 'HEAD~1'); assert.equal((await git.status(a)).detached, true);
  await assert.rejects(git.push(a), /detached/);
  await git.checkout(a, 'main');

  // remotes: rename and remove
  await git.remoteRename(a, 'origin', 'up'); assert.deepEqual((await git.remotes(a)).map((x) => x.name), ['up']);
  await assert.rejects(git.remoteAdd(a, 'bad', 'ext::sh -c touch% /tmp/x'), /Invalid remote URL/);
  await assert.rejects(git.remoteAdd(a, '-x', bare), /Invalid remote name/);
  await git.remoteRemove(a, 'up'); assert.deepEqual(await git.remotes(a), []);
});

test('branches: create from ref, rename, delete (force), merge with conflict then abort / continue', async () => {
  const repo = newRepo('merge'); allow(repo);
  w(repo, 'A.java', 'class A {\n  int a = 1;\n}\n'); await git.commit(repo, { message: 'init', all: true });
  await git.branchCreate(repo, 'feat'); w(repo, 'A.java', 'class A {\n  int a = 2;\n}\n'); await git.commit(repo, { message: 'feat', all: true });
  await git.checkout(repo, 'main'); w(repo, 'A.java', 'class A {\n  int a = 3;\n}\n'); await git.commit(repo, { message: 'main', all: true });
  await git.branchCreate(repo, 'fromfeat', 'feat', { checkout: false }); assert.equal(sh(repo, 'rev-parse', 'fromfeat'), sh(repo, 'rev-parse', 'feat'));
  await git.branchRename(repo, 'fromfeat', 'renamed'); assert.match(sh(repo, 'branch'), /renamed/);
  await assert.rejects(git.branchRename(repo, 'renamed', '-bad'), /Invalid name/);
  await assert.rejects(git.branchCreate(repo, 'a..b'), /Invalid name/);

  let m = await git.merge(repo, 'feat'); assert.equal(m.conflict, true);
  let st = await git.status(repo); assert.equal(st.state, 'merge'); assert.ok(st.files[0].conflict);
  await git.sequencer(repo, 'merge', 'abort'); st = await git.status(repo); assert.equal(st.state, null); assert.equal(st.files.length, 0);
  m = await git.merge(repo, 'feat'); assert.equal(m.conflict, true);
  await assert.rejects(git.sequencer(repo, 'merge', 'skip'), /Invalid action/);
  await assert.rejects(git.sequencer(repo, 'bisect', 'continue'), /Invalid operation/);
  const cont = await git.sequencer(repo, 'merge', 'continue'); assert.equal(cont.ok, false); // still unmerged
  w(repo, 'A.java', 'class A {\n  int a = 2;\n}\n'); await git.stage(repo, ['A.java']);
  await git.sequencer(repo, 'merge', 'continue'); assert.equal((await git.status(repo)).state, null);
  assert.match(sh(repo, 'log', '-1', '--format=%s'), /Merge branch 'feat'/);

  await git.branchDelete(repo, 'renamed'); assert.doesNotMatch(sh(repo, 'branch'), /renamed/);
  await git.branchCreate(repo, 'unmerged'); w(repo, 'z.txt', 'z'); await git.commit(repo, { message: 'unmerged', all: true }); await git.checkout(repo, 'main');
  await assert.rejects(git.branchDelete(repo, 'unmerged'), /not fully merged/);
  await git.branchDelete(repo, 'unmerged', true); assert.doesNotMatch(sh(repo, 'branch'), /unmerged/);
  const noff = await git.merge(repo, 'feat', { noFf: true }); assert.equal(noff.ok, true); // already up to date
});

test('rebase: conflict then abort, conflict then continue, skip', async () => {
  const repo = newRepo('rebase'); allow(repo);
  w(repo, 'f.txt', 'base\n'); await git.commit(repo, { message: 'base', all: true });
  await git.branchCreate(repo, 'topic'); w(repo, 'f.txt', 'topic\n'); await git.commit(repo, { message: 'topic change', all: true });
  w(repo, 't2.txt', 't2\n'); await git.commit(repo, { message: 'topic two', all: true });
  await git.checkout(repo, 'main'); w(repo, 'f.txt', 'main\n'); await git.commit(repo, { message: 'main change', all: true });
  await git.checkout(repo, 'topic');
  let res = await git.rebase(repo, 'main'); assert.equal(res.conflict, true); assert.equal((await git.status(repo)).state, 'rebase');
  await git.sequencer(repo, 'rebase', 'abort'); assert.equal((await git.status(repo)).state, null); assert.equal(r(repo, 'f.txt'), 'topic\n');
  res = await git.rebase(repo, 'main'); assert.equal(res.conflict, true);
  w(repo, 'f.txt', 'resolved\n'); await git.stage(repo, ['f.txt']);
  res = await git.sequencer(repo, 'rebase', 'continue'); assert.equal(res.ok, true);
  assert.equal(sh(repo, 'log', '--format=%s').trim(), 'topic two\ntopic change\nmain change\nbase');
  // skip drops the conflicting commit
  await git.branchCreate(repo, 'topic2', 'main~1'); w(repo, 'f.txt', 'other\n'); await git.commit(repo, { message: 'other', all: true });
  res = await git.rebase(repo, 'main'); assert.equal(res.conflict, true);
  res = await git.sequencer(repo, 'rebase', 'skip'); assert.equal(res.ok, true); assert.equal(sh(repo, 'log', '-1', '--format=%s').trim(), 'main change');
});

test('interactive rebase via the sequence editor helper: reorder, squash, reword, fixup, drop', async () => {
  const ask = createAskpass({ emit: () => {}, tmp });
  const g = createGit({ askpass: ask, trust }); const repo = newRepo('irebase'); allow(repo);
  w(repo, 'base.txt', 'b\n'); await g.commit(repo, { message: 'base', all: true });
  for (const n of ['one', 'two', 'three', 'four', 'five']) { w(repo, `${n}.txt`, n); await g.commit(repo, { message: n, all: true }); }
  const plan = await g.rebasePlan(repo, 'HEAD~5'); assert.deepEqual(plan.map((c) => c.subject), ['one', 'two', 'three', 'four', 'five']);
  const by = Object.fromEntries(plan.map((c) => [c.subject, c]));
  const items = [
    { action: 'pick', hash: by.three.hash, subject: 'three' }, { action: 'squash', hash: by.one.hash, subject: 'one' },
    { action: 'reword', hash: by.two.hash, subject: 'two' }, { action: 'fixup', hash: by.four.hash, subject: 'four' }, { action: 'drop', hash: by.five.hash, subject: 'five' }];
  const res = await g.rebaseInteractive(repo, 'HEAD~5', items, { [by.two.short]: 'two (reworded)\n\nwith body', bad: 'x' });
  assert.equal(res.ok, true, res.output);
  assert.deepEqual(sh(repo, 'log', '--format=%s').trim().split('\n'), ['two (reworded)', 'three', 'base']);
  assert.match(sh(repo, 'log', '-1', '--skip=1', '--format=%B'), /three[\s\S]*one/); // squash keeps both messages
  assert.ok(fs.existsSync(path.join(repo, 'four.txt')) && !fs.existsSync(path.join(repo, 'five.txt')));
  assert.ok(!fs.existsSync(path.join(repo, '.git', 'textmason-rebase-messages.json')));
  await assert.rejects(g.rebaseInteractive(repo, 'HEAD~1', [{ action: 'squash', hash: 'abcdef1' }]), /cannot be squashed/);

  // 'edit' stops; continue later still applies a pending reword
  w(repo, 'six.txt', '6'); await g.commit(repo, { message: 'six', all: true });
  w(repo, 'seven.txt', '7'); await g.commit(repo, { message: 'seven', all: true });
  const p2 = await g.rebasePlan(repo, 'HEAD~2');
  const stop = await g.rebaseInteractive(repo, 'HEAD~2', [{ action: 'edit', hash: p2[0].hash }, { action: 'reword', hash: p2[1].hash }], { [p2[1].hash]: 'seven, reworded' });
  assert.equal(stop.ok, true); assert.equal((await g.status(repo)).state, 'rebase');
  assert.ok(fs.existsSync(path.join(repo, '.git', 'textmason-rebase-messages.json')));
  await g.sequencer(repo, 'rebase', 'continue');
  assert.equal(sh(repo, 'log', '-1', '--format=%s').trim(), 'seven, reworded'); assert.equal((await g.status(repo)).state, null);
  assert.ok(!fs.existsSync(path.join(repo, '.git', 'textmason-rebase-messages.json')));
  // clone through the askpass-backed service, folder name from the URL; push follows tags
  const bare = path.join(tmp, 'irebase-remote.git'); sh(tmp, 'clone', '-q', '--bare', repo, bare);
  const c = await g.clone(bare, path.join(tmp, 'clones')); assert.equal(c, path.join(tmp, 'clones', 'irebase-remote')); allow(c);
  await g.tagCreate(c, 'v9', 'HEAD', 'nine'); await g.push(c, { tags: true }); assert.match(sh(bare, 'tag'), /v9/);
  await assert.rejects(g.graph(tmp), /not a git repository/i);
  assert.equal(await g.stage(c, null), true); assert.equal(await g.unstage(c, null), true);
  ask.dispose();
});

test('stash, cherry-pick, revert, reset modes, clean, discard', async () => {
  const repo = newRepo('misc'); allow(repo);
  w(repo, 'a.txt', 'a\n'); await git.commit(repo, { message: 'init', all: true });
  // stash
  w(repo, 'a.txt', 'changed\n'); w(repo, 'u.txt', 'untracked\n');
  await git.stashPush(repo, { message: 'wip one', includeUntracked: true });
  assert.equal(r(repo, 'a.txt'), 'a\n'); assert.ok(!fs.existsSync(path.join(repo, 'u.txt')));
  w(repo, 'a.txt', 'second\n'); await git.stashPush(repo);
  let list = await git.stashList(repo); assert.deepEqual(list.map((s) => [s.index, s.ref]), [[0, 'stash@{0}'], [1, 'stash@{1}']]);
  assert.match(list[1].message, /wip one/);
  await git.stashApply(repo, 1); assert.equal(r(repo, 'a.txt'), 'changed\n'); assert.equal((await git.stashList(repo)).length, 2);
  sh(repo, 'checkout', '--', 'a.txt'); fs.rmSync(path.join(repo, 'u.txt'));
  await git.stashApply(repo, 1, { pop: true }); assert.equal((await git.stashList(repo)).length, 1); assert.ok(fs.existsSync(path.join(repo, 'u.txt')));
  await assert.rejects(git.stashApply(repo, 0), /would be overwritten/);
  sh(repo, 'checkout', '--', 'a.txt'); await git.stashDrop(repo, 0); assert.deepEqual(await git.stashList(repo), []);
  await assert.rejects(git.stashDrop(repo, -1), /Invalid stash index/);
  fs.rmSync(path.join(repo, 'u.txt'));

  // cherry-pick and revert (with conflict + abort)
  await git.branchCreate(repo, 'side'); w(repo, 'side.txt', 's\n'); await git.commit(repo, { message: 'side', all: true });
  w(repo, 'a.txt', 'side a\n'); await git.commit(repo, { message: 'side a', all: true });
  const sideHash = sh(repo, 'rev-parse', 'HEAD~1').trim(); const sideA = sh(repo, 'rev-parse', 'HEAD').trim();
  await git.checkout(repo, 'main'); await git.cherryPick(repo, sideHash); assert.equal(r(repo, 'side.txt'), 's\n');
  w(repo, 'a.txt', 'main a\n'); await git.commit(repo, { message: 'main a', all: true });
  let res = await git.cherryPick(repo, sideA); assert.equal(res.conflict, true); assert.equal((await git.status(repo)).state, 'cherry-pick');
  await git.sequencer(repo, 'cherry-pick', 'abort'); assert.equal((await git.status(repo)).state, null);
  res = await git.revert(repo, 'HEAD~1'); assert.equal(res.ok, true); assert.ok(!fs.existsSync(path.join(repo, 'side.txt')));
  assert.match(sh(repo, 'log', '-1', '--format=%s'), /Revert "side"/);
  w(repo, 'a.txt', 'again\n'); await git.commit(repo, { message: 'again', all: true });
  res = await git.revert(repo, 'HEAD~2'); assert.equal(res.conflict, true); assert.equal((await git.status(repo)).state, 'revert');
  w(repo, 'a.txt', 'fixed\n'); await git.stage(repo, ['a.txt']); res = await git.sequencer(repo, 'revert', 'continue'); assert.equal(res.ok, true);

  // reset modes
  const head = sh(repo, 'rev-parse', 'HEAD').trim();
  await git.reset(repo, 'soft', 'HEAD~1'); assert.ok((await git.status(repo)).files.some((f) => f.staged));
  await git.reset(repo, 'mixed'); assert.ok((await git.status(repo)).files.every((f) => !f.staged));
  await git.reset(repo, 'hard', head); assert.equal((await git.status(repo)).files.length, 0);
  await assert.rejects(git.reset(repo, 'keep'), /Invalid reset mode/);

  // clean with preview, discard tracked + untracked
  w(repo, 'junk.txt', 'j'); w(repo, 'junkdir/x.txt', 'x'); w(repo, 'keep.txt', 'k');
  const prev = await git.cleanPreview(repo); assert.deepEqual(prev.sort(), ['junk.txt', 'junkdir/', 'keep.txt']);
  w(repo, 'we"ird\tname.txt', 'w'); assert.ok((await git.cleanPreview(repo)).includes('we"ird\tname.txt')); // quoted by git, unquoted here
  assert.deepEqual((await git.clean(repo, ['junk.txt', 'junkdir/', 'we"ird\tname.txt'])).removed, ['junk.txt', 'junkdir/', 'we"ird\tname.txt']);
  assert.deepEqual(await git.cleanPreview(repo), ['keep.txt']);
  assert.deepEqual(await git.clean(repo, []), { ok: true, removed: [] });
  w(repo, 'a.txt', 'dirty\n');
  w(repo, 'newdir/x.txt', 'x'); w(repo, 'newdir/y.txt', 'y');
  const d = await git.discard(repo, ['a.txt', path.join(repo, 'keep.txt'), 'newdir/']);
  assert.deepEqual([d.restored, d.removed.sort()], [['a.txt'], ['keep.txt', 'newdir']]); assert.equal((await git.status(repo)).files.length, 0);
  assert.deepEqual(await git.discard(repo, []), { ok: true, restored: [], removed: [] });
  await assert.rejects(git.discard(repo, ['../x']), /outside the repository/);
});

test('blame and graph', async () => {
  const repo = newRepo('hist'); allow(repo);
  w(repo, 'f.txt', 'one\ntwo\n'); await git.commit(repo, { message: 'first\n\nfull body', all: true });
  await git.branchCreate(repo, 'b'); w(repo, 'f.txt', 'one\nTWO\n'); await git.commit(repo, { message: 'second', all: true });
  await git.checkout(repo, 'main'); w(repo, 'g.txt', 'g'); await git.commit(repo, { message: 'on main', all: true });
  await git.merge(repo, 'b', { noFf: true });
  const bl = await git.blame(repo, path.join(repo, 'f.txt'));
  assert.deepEqual(bl.lines.map((l) => [l.line, l.summary]), [[1, 'first'], [2, 'second']]);
  assert.equal(bl.messages[bl.lines[0].hash], 'first\n\nfull body');
  const live = await git.blame(repo, 'f.txt', 'one\nedited\nTWO\n');
  assert.deepEqual(live.lines.map((l) => /^0+$/.test(l.hash)), [false, true, false]);
  const none = await git.blame(repo, 'g.txt', ''); assert.deepEqual(none.lines, []);

  const g = await git.graph(repo);
  assert.equal(g[0].parents.length, 2); assert.ok(g[0].refs.some((x) => /main/.test(x)));
  assert.ok(g.every((c) => Number.isInteger(c.lane) && Array.isArray(c.segments)));
  assert.ok(g.some((c) => c.lane === 1));
  assert.equal((await git.graph(repo, { max: 1, all: false })).length, 1);
  assert.deepEqual(await git.graph(newRepo('emptyhist')), []);

  const root = g[g.length - 1]; assert.deepEqual(root.parents, []);
});

test('init, raw command runner, op dispatch, tty guard', async () => {
  const dir = path.join(tmp, 'fresh-init');
  assert.equal(await git.init(dir), dir); allow(dir);
  const out = await git.raw(dir, ['status', '--short', '--branch']); assert.equal(out.ok, true); assert.match(out.stdout, /## No commits yet on (main|master)/);
  const bad = await git.raw(dir, ['log']); assert.equal(bad.ok, false); assert.match(bad.stderr, /does not have any commits/);
  await assert.rejects(git.raw(dir, ['add', '-p']), /\[tty\].*terminal/);
  await assert.rejects(git.raw(dir, []), /Invalid Git command/);
  for (const bad of [['-c', 'core.pager=sh', 'log'], ['-C', '/', 'status'], ['--git-dir=/x', 'log'], ['--work-tree', '/', 'status'], ['--exec-path=/x', 'log'], ['config', 'core.editor', 'x'],
    ['fetch', '--upload-pack=touch /tmp/x'], ['fetch', '-u', 'x'], ['push', '--receive-pack=x'], ['push', '--exec=x'], ['log', '--ext-diff'], ['difftool'], ['mergetool'], ['filter-branch'],
    ['submodule', 'foreach', 'touch x'], ['rebase', '-x', 'touch x', 'HEAD~1'], ['grep', '-Ocat', 'x'], ['log', '--output=/tmp/x'], ['credential-store', 'get'], ['clone', 'x'], ['archive', '--remote=x']]) {
    await assert.rejects(git.raw(dir, bad), /\[(refused|tty)\]/, bad.join(' '));
  }
  sh(dir, 'config', 'alias.boom', '!touch /tmp/tm-alias-ran'); await assert.rejects(git.raw(dir, ['boom']), /alias/);
  sh(dir, 'config', 'alias.st', 'status'); await assert.rejects(git.raw(dir, ['st']), /alias/);
  assert.equal((await git.raw(dir, ['--no-pager', 'status', '--short'])).ok, true);
  assert.equal(fs.existsSync('/tmp/tm-alias-ran'), false);
  trusted.delete(fs.realpathSync(dir)); await assert.rejects(git.raw(dir, ['status']), /untrusted/); allow(dir);
  await assert.rejects(git.raw(dir, [1]), /Invalid Git command/);
  assert.equal((await git.op('raw', dir, ['version'])).ok, true);
  await assert.rejects(async () => git.op('run', dir, ['status']), /Unknown Git operation/);
  await assert.rejects(async () => git.op('nope'), /Unknown Git operation/);
  assert.equal(git.cancel(12345), false);
});

test('long operations can be cancelled; spawn failure and messages', async () => {
  const repo = newRepo('cancel'); allow(repo);
  const started = [];
  const g = createGit({ trust, onProgress: (e) => { started.push(e); if (e.state === 'start') setTimeout(() => g.cancel(e.op), 50); } }); allow(repo);
  w(repo, '.git/hooks/pre-commit', '#!/bin/sh\nsleep 5\n'); fs.chmodSync(path.join(repo, '.git/hooks/pre-commit'), 0o755); w(repo, 's.txt', 's');
  await assert.rejects(g.commit(repo, { message: 'slow', all: true }), /Cancelled/);
  assert.ok(started.some((e) => e.state === 'end'));
  await assert.rejects(createGit({ bin: 'git-does-not-exist-tm', trust }).blame(repo, 'x'), /Git was not found/);
  assert.equal(gitMessage('', '', 3), 'git exited with code 3');
  assert.equal(gitMessage('hint: x\nfatal: y\n', ''), 'fatal: y');
  assert.equal(gitMessage('', 'out\n'), 'out');
});

test('askpass: helper round trip through the socket, refusal of unknown tokens, cancel and timeout', async () => {
  const prompts = [];
  let answer = (p) => (/Username/.test(p.prompt) ? 'alice' : 's3cret');
  const ask = createAskpass({ tmp, timeoutMs: 400, emit: (ch, p) => { prompts.push([ch, p]); const a = answer(p); if (a !== undefined) setTimeout(() => ask.reply(p.id, a), 5); } });
  const runHelper = (env, prompt) => new Promise((resolve) => {
    const c = spawn(env.GIT_ASKPASS, [prompt], { env: { ...process.env, ...env } }); let out = '';
    c.stdout.on('data', (d) => { out += d; }); c.on('close', (code) => resolve({ code, out }));
  });
  const pass = await ask.env();
  assert.ok(fs.existsSync(pass.env.GIT_ASKPASS)); assert.equal(pass.env.SSH_ASKPASS, pass.env.GIT_ASKPASS); assert.equal(pass.env.SSH_ASKPASS_REQUIRE, 'force');
  assert.deepEqual(await runHelper(pass.env, "Password for 'https://x': "), { code: 0, out: 's3cret\n' });
  assert.equal(prompts.at(-1)[0], 'git:askpass'); assert.equal(prompts.at(-1)[1].secret, true);

  // real git: credential fill asks through GIT_ASKPASS
  const cred = await new Promise((resolve) => { const c = spawn('git', ['-c', 'credential.helper=', 'credential', 'fill'], { env: { ...ENV, ...pass.env, GIT_TERMINAL_PROMPT: '0' } }); let o = ''; c.stdout.on('data', (d) => { o += d; }); c.on('close', () => resolve(o)); c.stdin.end('protocol=https\nhost=example.invalid\n\n'); });
  assert.match(cred, /username=alice/); assert.match(cred, /password=s3cret/);
  assert.equal(prompts.at(-2)[1].secret, false);

  answer = () => null; // user cancelled
  assert.equal((await runHelper(pass.env, 'Password: ')).code, 1);
  answer = () => undefined; // never answered: times out
  assert.equal((await runHelper(pass.env, 'Password: ')).code, 1);
  assert.equal(ask.reply(999, 'x'), false);
  pass.release(); answer = () => 'late';
  assert.equal((await runHelper(pass.env, 'Password: ')).code, 1); // token revoked after the operation
  assert.equal((await runHelper({ ...pass.env, TEXTMASON_ASKPASS_TOKEN: '' }, 'x')).code, 1);
  // garbage on the socket is refused
  const net = await import('node:net');
  const reply = await new Promise((resolve) => { const s = net.connect(ask.pipe); let b = ''; s.on('data', (d) => { b += d; }); s.on('end', () => resolve(b)); s.write('not json\n'); });
  assert.match(reply, /refused/);
  // a second env reuses the server; rebase helpers point at the same helper script
  const p2 = await ask.env({ rebaseTodo: 'pick abc\n', messagesFile: path.join(tmp, 'm.json'), gitDir: tmp });
  assert.match(p2.env.GIT_SEQUENCE_EDITOR, /askpass-helper\.cjs" --textmason-seq-editor$/); assert.match(p2.env.GIT_EDITOR, /--textmason-msg-editor$/);
  assert.equal(fs.readFileSync(p2.env.TEXTMASON_REBASE_TODO, 'utf8'), 'pick abc\n'); p2.release(); assert.ok(!fs.existsSync(p2.env.TEXTMASON_REBASE_TODO));
  // oversized garbage is dropped; a prompt left open is cancelled by dispose
  await new Promise((resolve) => { const s = net.connect(ask.pipe); s.on('close', resolve); s.on('error', resolve); s.write('x'.repeat(70000)); });
  const p3 = await ask.env(); answer = () => undefined;
  const pending = runHelper(p3.env, ''); await new Promise((res) => setTimeout(res, 150));
  ask.dispose(); assert.equal((await pending).code, 1); assert.equal(prompts.at(-1)[1].prompt, '');
  ask.dispose();
});

test('askpass on Windows: an installed build is GIT_ASKPASS itself (no cmd.exe); development builds use a .cmd wrapper', async () => {
  const exe = 'C:\\Program Files\\TextMason\\TextMason.exe';
  const ask = createAskpass({ tmp, platform: 'win32', launch: [exe], pipe: path.join(tmp, 'win.sock'), emit: () => {} });
  const res = await ask.env({ rebaseTodo: '' });
  assert.deepEqual([res.env.GIT_ASKPASS, res.env.SSH_ASKPASS, res.env.TEXTMASON_GIT_HELPER], [exe, exe, 'askpass']);
  assert.equal(res.env.GIT_SEQUENCE_EDITOR, '"C:/Program Files/TextMason/TextMason.exe" --textmason-seq-editor');
  assert.equal(res.env.ELECTRON_RUN_AS_NODE, undefined);
  ask.dispose();
  const { helperRequest } = (await import('../../src/main/askpass-helper.cjs')).default;
  assert.deepEqual(helperRequest([exe, `Password for 'https://a"&calc': `], { TEXTMASON_GIT_HELPER: 'askpass' }), { mode: '--textmason-askpass', args: [`Password for 'https://a"&calc': `] });
  assert.equal(helperRequest([exe, 'file.txt', 'more'], { TEXTMASON_GIT_HELPER: 'askpass' }), null);
  assert.equal(helperRequest([exe, 'file.txt'], {}), null);
  const dev = createAskpass({ tmp, platform: 'win32', launch: ['C:\\e\\electron.exe', 'C:\\src\\app'], pipe: path.join(tmp, 'win2.sock'), emit: () => {} });
  const r2 = await dev.env();
  assert.equal(fs.readFileSync(r2.env.GIT_ASKPASS, 'utf8'), '@echo off\r\n"C:\\e\\electron.exe" "C:\\src\\app" --textmason-askpass %1\r\n');
  assert.equal(r2.env.TEXTMASON_GIT_HELPER, undefined);
  dev.dispose();
});

test('askpass recovers when its temp folder vanishes or listening fails; release() closes open prompts', async () => {
  const emitted = [];
  const ask = createAskpass({ tmp, emit: (ch, p) => emitted.push(p) });
  const p1 = await ask.env(); fs.rmSync(path.dirname(p1.env.GIT_ASKPASS), { recursive: true, force: true }); // e.g. a temp cleaner
  const p2 = await ask.env(); assert.ok(fs.existsSync(p2.env.GIT_ASKPASS)); assert.notEqual(p2.env.GIT_ASKPASS, p1.env.GIT_ASKPASS);
  const run = spawn(p2.env.GIT_ASKPASS, ['Username for x: '], { env: { ...process.env, ...p2.env } });
  const code = new Promise((r) => run.on('close', r));
  while (!emitted.length) await new Promise((r) => setTimeout(r, 20));
  assert.equal(emitted[0].secret, false); // a user name is not masked; everything else is
  p2.release(); assert.equal(await code, 1); assert.equal(ask.reply(emitted[0].id, 'late'), false);
  ask.dispose();
  const busy = path.join(tmp, 'busy.sock'); fs.writeFileSync(busy, 'not a socket');
  const broken = createAskpass({ tmp, pipe: busy, emit: () => {} });
  await assert.rejects(broken.env(), /EADDRINUSE/);
  fs.rmSync(busy); const ok = await broken.env(); assert.ok(ok.env.GIT_ASKPASS); broken.dispose();
});

test('POSIX wrapper quotes paths with spaces and quotes', async () => {
  const ask = createAskpass({ tmp, launch: ["/opt/Text Mason/it's", '--no-sandbox'], emit: () => {} });
  const res = await ask.env({ messagesFile: '/m.json', gitDir: '/g' });
  assert.equal(fs.readFileSync(res.env.GIT_ASKPASS, 'utf8'), `#!/bin/sh\nexec '/opt/Text Mason/it'\\''s' '--no-sandbox' --textmason-askpass "$@"\n`);
  assert.equal(res.env.GIT_EDITOR, `"/opt/Text Mason/it's" "--no-sandbox" --textmason-msg-editor`);
  ask.dispose();
});

test('helper switch: untrusted arguments and environment are refused', async () => {
  const { helperRequest, runGitHelper } = (await import('../../src/main/askpass-helper.cjs')).default;
  assert.equal(helperRequest(['/x/TextMason', 'file.txt']), null);
  assert.deepEqual(helperRequest(['/x/TextMason', '--no-sandbox', '.', '--textmason-askpass', 'Password', 'for x']), { mode: '--textmason-askpass', args: ['Password', 'for x'] });
  assert.equal(await runGitHelper({ mode: '--textmason-askpass', args: ['p'] }, { TEXTMASON_ASKPASS_PIPE: '/nope', TEXTMASON_ASKPASS_TOKEN: 'short' }), 1);
  assert.equal(await runGitHelper({ mode: '--textmason-askpass', args: ['p'] }, { TEXTMASON_ASKPASS_PIPE: path.join(tmp, 'missing.sock'), TEXTMASON_ASKPASS_TOKEN: 'a'.repeat(48) }), 1);
  assert.equal(await runGitHelper({ mode: '--other', args: [] }, {}), 1);
  // a fake prompt server: oversized, malformed and valid replies
  const net = await import('node:net'); const sockPath = path.join(tmp, 'fake.sock'); let reply = '';
  const server = net.createServer((c) => c.on('data', () => c.end(reply))); await new Promise((r) => server.listen(sockPath, r));
  const env0 = { TEXTMASON_ASKPASS_PIPE: sockPath, TEXTMASON_ASKPASS_TOKEN: 'b'.repeat(48) }; const outs = []; const out = (x) => outs.push(x);
  reply = 'x'.repeat(70000); assert.equal(await runGitHelper({ mode: '--textmason-askpass', args: ['p'] }, env0, out), 1);
  reply = 'not json\n'; assert.equal(await runGitHelper({ mode: '--textmason-askpass', args: ['p'] }, env0, out), 1);
  reply = '{"answer":"multi\\nline"}\n'; assert.equal(await runGitHelper({ mode: '--textmason-askpass', args: ['p'] }, env0, out), 0);
  assert.deepEqual(outs, ['multiline\n']); server.close();
  const gd = path.join(tmp, 'fakegit'); fs.mkdirSync(path.join(gd, 'rebase-merge'), { recursive: true });
  const todo = path.join(tmp, 'plan.txt'); fs.writeFileSync(todo, 'pick abc\n');
  const env = { TEXTMASON_GIT_DIR: gd, TEXTMASON_REBASE_TODO: todo, TEXTMASON_REBASE_MESSAGES: path.join(tmp, 'msgs.json') };
  assert.equal(await runGitHelper({ mode: '--textmason-seq-editor', args: [path.join(tmp, 'elsewhere', 'git-rebase-todo')] }, env), 1); // outside .git
  assert.equal(await runGitHelper({ mode: '--textmason-seq-editor', args: [path.join(gd, 'config')] }, env), 1); // not the todo file
  assert.equal(await runGitHelper({ mode: '--textmason-seq-editor', args: [path.join(gd, 'rebase-merge', 'git-rebase-todo')] }, { ...env, TEXTMASON_GIT_DIR: '' }), 1);
  assert.equal(await runGitHelper({ mode: '--textmason-seq-editor', args: [path.join(gd, 'rebase-merge', 'git-rebase-todo')] }, env), 0);
  assert.equal(fs.readFileSync(path.join(gd, 'rebase-merge', 'git-rebase-todo'), 'utf8'), 'pick abc\n');
  fs.writeFileSync(env.TEXTMASON_REBASE_MESSAGES, JSON.stringify({ abcdef1: 'new message' }));
  const msg = path.join(gd, 'COMMIT_EDITMSG'); fs.writeFileSync(msg, 'old\n');
  assert.equal(await runGitHelper({ mode: '--textmason-msg-editor', args: [msg] }, env), 0); assert.equal(fs.readFileSync(msg, 'utf8'), 'old\n'); // no rebase progress yet
  fs.writeFileSync(path.join(gd, 'rebase-merge', 'done'), 'pick 1234567 a\nreword abcdef1234 b\n');
  assert.equal(await runGitHelper({ mode: '--textmason-msg-editor', args: [msg] }, env), 0); assert.equal(fs.readFileSync(msg, 'utf8'), 'new message\n');
  assert.equal(await runGitHelper({ mode: '--textmason-msg-editor', args: [path.join(tmp, 'x')] }, env), 1);
  assert.equal(await runGitHelper({ mode: '--textmason-msg-editor', args: [msg] }, { ...env, TEXTMASON_REBASE_MESSAGES: path.join(tmp, 'none.json') }), 1); // read error
});

// The installed build starts the TextMason executable itself with the helper switch (the runAsNode fuse is off).
const ELECTRON = path.resolve('node_modules/electron/dist/electron' + (process.platform === 'win32' ? '.exe' : ''));
test('helper switch through the real Electron binary: askpass round trip, git credential fill, interactive rebase editors', { skip: !fs.existsSync(ELECTRON) }, async () => {
  const launch = [ELECTRON, '--no-sandbox', path.resolve('.')];
  const ask = createAskpass({ tmp, launch, emit: (ch, p) => setTimeout(() => ask.reply(p.id, /Username/.test(p.prompt) ? 'bob' : 'pw from electron'), 5) });
  const pass = await ask.env();
  const viaWrapper = await new Promise((resolve) => { const c = spawn(pass.env.GIT_ASKPASS, ["Password for 'https://h': "], { env: { ...process.env, ...pass.env } }); let o = ''; c.stdout.on('data', (d) => { o += d; }); c.on('close', (code) => resolve({ code, o })); });
  assert.deepEqual(viaWrapper, { code: 0, o: 'pw from electron\n' });
  const cred = await new Promise((resolve) => { const c = spawn('git', ['-c', 'credential.helper=', 'credential', 'fill'], { env: { ...ENV, ...pass.env, GIT_TERMINAL_PROMPT: '0' } }); let o = ''; c.stdout.on('data', (d) => { o += d; }); c.on('close', () => resolve(o)); c.stdin.end('protocol=https\nhost=example.invalid\n\n'); });
  assert.match(cred, /username=bob\npassword=pw from electron/);
  const bad = await new Promise((resolve) => { const c = spawn(pass.env.GIT_ASKPASS, ['Password: '], { env: { ...process.env, ...pass.env, TEXTMASON_ASKPASS_TOKEN: 'f'.repeat(48) } }); let o = ''; c.stdout.on('data', (d) => { o += d; }); c.on('close', (code) => resolve({ code, o })); });
  assert.deepEqual(bad, { code: 1, o: '' }); // a guessed token is refused by the server
  pass.release();

  const g = createGit({ askpass: ask, trust }); const repo = newRepo('electron-rebase'); allow(repo);
  for (const n of ['base', 'one', 'two']) { w(repo, `${n}.txt`, n); await g.commit(repo, { message: n, all: true }); }
  const plan = await g.rebasePlan(repo, 'HEAD~2');
  const res = await g.rebaseInteractive(repo, 'HEAD~2', [{ action: 'reword', hash: plan[1].hash }, { action: 'pick', hash: plan[0].hash }], { [plan[1].hash]: 'two, reworded in Electron' });
  assert.equal(res.ok, true, res.output);
  assert.deepEqual(sh(repo, 'log', '--format=%s').trim().split('\n'), ['one', 'two, reworded in Electron', 'base']);
  ask.dispose();
});
