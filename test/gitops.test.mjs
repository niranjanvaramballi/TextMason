// Unit tests: Git operation parsers, argument splitting, TTY guard, rebase todo and graph lane layout (FR-GIT ops).
import test from 'node:test';
import assert from 'node:assert/strict';
import * as G from '../src/core/gitParse.mjs';
import { layoutGraph } from '../src/core/gitGraph.mjs';

test('ref, remote name and URL validation', () => {
  for (const ok of ['main', 'feature/x', 'v1.0', 'fix-1_2', 'fonctionnalité']) assert.ok(G.isSafeRefName(ok), ok);
  for (const bad of ['', '-x', '.x', 'x.', 'a..b', 'a//b', 'a/.b', 'x.lock', 'a.lock/b', 'HEAD', 'a b', 'a~1', 'a^', 'a:b', '/a', 'a/', null, 'x'.repeat(201)]) assert.equal(G.isSafeRefName(bad), false, String(bad));
  assert.ok(G.isSafeRemoteName('origin')); assert.ok(G.isSafeRemoteName('up_stream.2'));
  for (const bad of ['', '-o', 'a b', 'x.lock', '.x', 3]) assert.equal(G.isSafeRemoteName(bad), false, String(bad));
  for (const ok of ['https://h/r.git', 'git@h:r.git', '/srv/r.git', 'C:\\repos\\r']) assert.ok(G.isSafeRemoteUrl(ok), ok);
  for (const bad of ['', '-u', '--upload-pack=x', 'ext::sh -c x', 'EXT::x', 'fd::3', 'persistent-https::h/r', 'a\nb', null, 'https://u:pw@h/r', 'http://:pw@h', 'https://h/a"b', 'https://h/%41', 'h:r&calc', 'h|x', 'h<x', 'h>x', 'h^x', 'h`x', 'h\x7f']) assert.equal(G.isSafeRemoteUrl(bad), false, String(bad));
  assert.ok(G.isSafeRemoteUrl('https://user@h/r.git'));
});

test('tracking, stash, tags, remotes, clean preview parsing', () => {
  assert.deepEqual(G.parseTracking('origin/main\x1fahead 2, behind 3\n'), { upstream: 'origin/main', ahead: 2, behind: 3, gone: false });
  assert.deepEqual(G.parseTracking('origin/main\x1f\n'), { upstream: 'origin/main', ahead: 0, behind: 0, gone: false });
  assert.deepEqual(G.parseTracking('origin/x\x1fgone'), { upstream: 'origin/x', ahead: 0, behind: 0, gone: true });
  assert.deepEqual(G.parseTracking(''), { upstream: null, ahead: 0, behind: 0, gone: false });
  const H = (c) => c.repeat(40); const z = (...f) => f.join('\0') + '\0';
  assert.deepEqual(G.parseStashList(z(H('0'), 'stash@{0}', 'On main: wip', '2024-01-01T00:00:00Z', H('1'), 'stash@{1}', 'WIP on main: abc x', '2024-01-02T00:00:00Z', H('2'), 'not-a-stash', 'x', 'd')),
    [{ index: 0, ref: 'stash@{0}', hash: H('0'), message: 'On main: wip', date: '2024-01-01T00:00:00Z' }, { index: 1, ref: 'stash@{1}', hash: H('1'), message: 'WIP on main: abc x', date: '2024-01-02T00:00:00Z' }]);
  assert.deepEqual(G.parseTags('v1\0commit\0subject of commit\nv2\0tag\0Release 2\n'), [{ name: 'v1', annotated: false, subject: '' }, { name: 'v2', annotated: true, subject: 'Release 2' }]);
  assert.deepEqual(G.parseRemotes('origin\thttps://u:tok@a/r (fetch)\norigin\tssh://b (push)\nup\t/p (fetch)\nnoise\n'), [{ name: 'origin', fetchUrl: 'https://u:***@a/r', pushUrl: 'ssh://b' }, { name: 'up', fetchUrl: '/p', pushUrl: '' }]);
  assert.equal(G.maskUrl('https://tok@h/r'), 'https://tok@h/r'); assert.equal(G.maskUrl('git@h:r'), 'git@h:r');
  assert.deepEqual(G.parseCleanPreview('Would remove a.txt\nWould remove dir/\nWould remove "we\\"ird\\tn\\303\\251.txt"\nother\n'), ['a.txt', 'dir/', 'we"ird\tné.txt']);
  assert.equal(G.unquotePath('"\\a\\b\\n\\\\ 😀"'), '\x07\b\n\\ 😀'); assert.equal(G.unquotePath('"'), '"'); assert.equal(G.unquotePath('plain'), 'plain');
});

test('graph log and blame porcelain parsing', () => {
  const A = 'a'.repeat(40); const B = 'b'.repeat(40); const C = 'c'.repeat(40); const z = (...f) => f.join('\0') + '\0';
  const g = G.parseGraphLog(z(A, `${B} ${C}`, 'HEAD -> main, tag: v1, origin/main', 'Ann', 'a@x', '2024-01-01T00:00:00Z', 'Merge', B, '', '', 'Bob', 'b@x', '2024', ''));
  assert.deepEqual(g[0], { hash: A, short: 'aaaaaaa', parents: [B, C], refs: ['HEAD -> main', 'tag:v1', 'origin/main'], author: 'Ann', email: 'a@x', date: '2024-01-01T00:00:00Z', subject: 'Merge' });
  assert.deepEqual([g[1].parents, g[1].refs, g[1].subject], [[], [], '']);
  // a commit message cannot forge records: separators inside it are text, hashes are validated and unique
  const forged = G.parseLog(z(A, 'aaaaaaa', 'Eve', '2024', `x\x1e${B}\x1fs\x1fEve`, 'not-a-hash', 's', 'n', 'd', 'x', A, 'dup', 'n', 'd', 'x'));
  assert.deepEqual(forged.map((c) => [c.hash, c.subject]), [[A, `x\x1e${B}\x1fs\x1fEve`]]);
  assert.deepEqual(G.parseMessages(z(A, 'body\x1e\x1fmore\n', B, '  b  ')), { [A]: 'body\x1e\x1fmore', [B]: 'b' });
  const h1 = '1'.repeat(40); const h2 = '2'.repeat(40);
  const out = [`${h1} 1 1 2`, 'author Ann', 'author-mail <a@x>', 'author-time 1700000000', 'author-tz +0000', 'summary first', 'filename f', '\tone',
    `${h1} 2 2`, '\ttwo', `${h2} 3 3 1`, 'author Not Committed Yet', 'author-mail <not.committed.yet>', 'author-time 1700000001', 'summary Version of f from f', 'previous x f', 'filename f', '\tthree', ''].join('\n');
  const b = G.parseBlame(out);
  assert.deepEqual(b.map((l) => [l.line, l.hash === h1, l.author, l.summary]), [[1, true, 'Ann', 'first'], [2, true, 'Ann', 'first'], [3, false, 'Not Committed Yet', 'Version of f from f']]);
  assert.deepEqual([b[0].email, b[0].time], ['a@x', 1700000000]);
  assert.deepEqual(G.parseBlame('stray line\n'), []);
  const h256 = 'e'.repeat(64); assert.equal(G.parseBlame(`${h256} 1 1 1\nauthor X\nsummary s\n\tline\n`)[0].hash, h256);
});

test('splitArgs: quotes, escapes, Windows paths, errors', () => {
  assert.deepEqual(G.splitArgs('log --oneline  -5'), ['log', '--oneline', '-5']);
  assert.deepEqual(G.splitArgs(`commit -m "fix: a \\"b\\" c" --author='A B <a@b>'`), ['commit', '-m', 'fix: a "b" c', '--author=A B <a@b>']);
  assert.deepEqual(G.splitArgs('show "C:\\dir\\x" "" \'\''), ['show', 'C:\\dir\\x', '', '']);
  assert.deepEqual(G.splitArgs('a "b\\\\c"'), ['a', 'b\\c']);
  assert.deepEqual(G.splitArgs('   '), []);
  assert.deepEqual(G.splitArgs('echo $HOME;rm `x` | y'), ['echo', '$HOME;rm', '`x`', '|', 'y']); // no shell: metacharacters are plain text
  assert.throws(() => G.splitArgs('a "b'), /Unterminated " quote/);
  assert.throws(() => G.splitArgs("a 'b"), /Unterminated ' quote/);
});

test('ttyOnlyReason flags commands that need a terminal', () => {
  const t = (s) => G.ttyOnlyReason(G.splitArgs(s));
  for (const ok of ['log -p', 'status', 'commit -m x', 'commit -am x', 'commit --amend --no-edit', 'commit -F f', 'grep -e x', 'tag v1', 'tag -a v1 -m msg', '-C dir log', 'diff --stat', 'stash list', 'rebase main', 'merge feat']) assert.equal(t(ok), null, ok);
  for (const bad of ['', '--version-only-flags', 'add -p', 'add --interactive', 'rebase -i HEAD~2', 'commit', 'commit --amend', 'tag -a v1', 'difftool', 'mergetool', 'gui', 'help log', 'clean -i', 'merge -e x', 'checkout -p']) assert.ok(t(bad), bad);
});

test('rawRefusal: options and commands that run programs, change config or leave the repository', () => {
  const r = (s) => G.rawRefusal(G.splitArgs(s));
  for (const ok of ['log --oneline -5', '--no-pager log', '-P status', 'push -u origin main', 'add -u', 'log -c', 'grep -e x', 'fetch --prune', 'rebase main', 'branch --remotes', 'format-patch --stdout -1']) assert.equal(r(ok), null, ok);
  for (const bad of ['-c a=b log', '-C / status', '--git-dir=/x log', '--work-tree=/ status', '--exec-path=/x log', '--namespace=x log', 'config --list', 'clone x', 'init', 'filter-branch',
    'submodule foreach x', 'send-email x', 'credential-cache exit', 'maintenance start', 'worktree add /x', 'fetch --upload-pack=x', 'fetch -u x', 'pull -vu x', 'ls-remote -u x h', 'push --receive-pack=x',
    'push --exec=x', 'log --ext-diff', 'diff --output=/x', 'rebase -x "touch x" main', 'rebase --exec=x main', 'archive -o /x HEAD', 'archive --remote=x', 'format-patch -o /x -1', 'grep -Ocat x', 'grep --open-files-in-pager=x y', 'clone --template=/x', 'commit --config x']) assert.ok(r(bad), bad);
  assert.equal(G.rawRefusal(['--no-pager']), null); // no subcommand: the tty guard explains
});

test('buildTodo validates actions, hashes and the first kept commit', () => {
  assert.equal(G.buildTodo([{ action: 'pick', hash: 'abc1234', subject: 'a\nb' }, { action: 'fixup', hash: 'def5678' }]), 'pick abc1234 a b\nfixup def5678 \n');
  assert.equal(G.buildTodo([{ action: 'drop', hash: 'abc1234' }, { action: 'pick', hash: 'def5678', subject: 's' }]), 'drop abc1234 \npick def5678 s\n');
  assert.equal(G.buildTodo([{ action: 'pick', hash: 'f'.repeat(64) }]), `pick ${'f'.repeat(64)} \n`); // SHA-256
  assert.throws(() => G.buildTodo([]), /empty/); assert.throws(() => G.buildTodo(null), /empty/);
  assert.throws(() => G.buildTodo([{ action: 'exec', hash: 'abc1234' }]), /Unknown rebase action/);
  assert.throws(() => G.buildTodo([{ action: 'pick', hash: 'zz; rm -rf' }]), /Invalid commit/);
  assert.throws(() => G.buildTodo([{ action: 'drop', hash: 'abc1234' }, { action: 'squash', hash: 'def5678' }]), /cannot be squashed/);
  assert.deepEqual(G.REBASE_ACTIONS, ['pick', 'reword', 'edit', 'squash', 'fixup', 'drop']);
});

test('graph lanes: linear history stays in lane 0', () => {
  const rows = layoutGraph([{ hash: 'c', parents: ['b'] }, { hash: 'b', parents: ['a'] }, { hash: 'a', parents: [] }]);
  assert.deepEqual(rows.map((r) => [r.lane, r.width]), [[0, 1], [0, 1], [0, 1]]);
  assert.deepEqual(rows[0].segments, [[0, 0.5, 0, 1, 0]]);
  assert.deepEqual(rows[1].segments, [[0, 0, 0, 0.5, 0], [0, 0.5, 0, 1, 0]]);
  assert.deepEqual(rows[2].segments, [[0, 0, 0, 0.5, 0]]);
});

test('graph lanes: merge opens a second lane that closes at the fork point', () => {
  // m merges f into a; both come from b
  const rows = layoutGraph([{ hash: 'm', parents: ['a', 'f'] }, { hash: 'f', parents: ['b'] }, { hash: 'a', parents: ['b'] }, { hash: 'b', parents: [] }]);
  assert.deepEqual(rows.map((r) => r.lane), [0, 1, 0, 0]);
  assert.deepEqual(rows[0].segments, [[0, 0.5, 1, 1, 1], [0, 0.5, 0, 1, 0]]);
  assert.deepEqual(rows[1].segments, [[1, 0, 1, 0.5, 1], [1, 0.5, 1, 1, 1], [0, 0, 0, 1, 0]]); // lane 0 passes straight through
  assert.deepEqual(rows[3].segments, [[0, 0, 0, 0.5, 0], [1, 0, 0, 0.5, 1]]); // lane 1 converges on b
  assert.equal(rows[3].width, 2);
  assert.notEqual(rows[1].colour, rows[0].colour);
});

test('graph lanes: separate branch tips, freed lanes are reused, merge parent already in a lane', () => {
  const rows = layoutGraph([
    { hash: 't1', parents: ['x'] }, { hash: 't2', parents: ['x'] }, // two tips on the same parent
    { hash: 'x', parents: ['y'] },
    { hash: 'n', parents: ['y', 'z'] }, // unrelated tip whose second parent is new
    { hash: 'y', parents: ['z'] }, { hash: 'z', parents: [] },
  ]);
  assert.deepEqual(rows.map((r) => r.lane), [0, 1, 0, 1, 0, 0]);
  const has = (row, seg) => rows[row].segments.some((s) => s.slice(0, 4).join() === seg.join());
  assert.ok(has(3, [1, 0.5, 1, 1]) && has(3, [1, 0.5, 2, 1]) && has(3, [0, 0, 0, 1])); // n keeps its lane; z gets a new one; lane 0 passes
  assert.ok(has(4, [1, 0, 0, 0.5])); // both lanes waiting for y converge on it
  assert.equal(rows[5].width, 3);
  assert.deepEqual(layoutGraph([]), []);
  // a freed middle lane is reused by the next new tip; a merge never reuses its own lane for the second parent
  const r2 = layoutGraph([{ hash: 'a', parents: ['r'] }, { hash: 'b', parents: ['q'] }, { hash: 'c', parents: ['r'] }, { hash: 'q', parents: [] }, { hash: 'd', parents: ['r', 's'] }, { hash: 'r', parents: [] }, { hash: 's', parents: [] }]);
  assert.deepEqual(r2.map((r) => r.lane), [0, 1, 2, 1, 1, 0, 3]);
});
