// Unit tests: diff engine and merge engine (FR-DIFF, FR-MRG, AT-016..035).
import test from 'node:test';
import assert from 'node:assert/strict';
import * as D from '../src/core/diff.mjs';
import * as M from '../src/core/merge.mjs';

const lcsLen = (a, b) => { const L = Array.from({ length: a.length + 1 }, () => new Array(b.length + 1).fill(0)); for (let i = a.length - 1; i >= 0; i--) for (let j = b.length - 1; j >= 0; j--) L[i][j] = a[i] === b[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]); return L[0][0]; };

test('splitWithEol keeps terminators and handles empty text', () => {
  assert.deepEqual(D.splitWithEol('a\r\nb\nc'), { lines: ['a', 'b', 'c'], eols: ['\r\n', '\n', ''] });
  assert.deepEqual(D.splitWithEol(''), { lines: [''], eols: [''] });
  assert.deepEqual(D.splitWithEol('x\r'), { lines: ['x'], eols: ['\r'] });
});

test('lineKey applies ignore options', () => {
  assert.equal(D.lineKey('  A  b ', '\n', { ignoreWhitespace: true, ignoreCase: true }), 'a b');
  assert.notEqual(D.lineKey('a', '\r\n', { ignoreEol: false }), D.lineKey('a', '\n', { ignoreEol: false }));
  assert.equal(D.lineKey('a', '\r\n'), D.lineKey('a', '\n'));
});

test('matchSequences returns a valid longest common subsequence (fuzz)', () => {
  let seed = 7; const rnd = () => ((seed = (seed * 1103515245 + 12345) % 2147483648) / 2147483648);
  for (let t = 0; t < 400; t++) {
    const g = () => Array.from({ length: Math.floor(rnd() * 25) }, () => 'abcd'[Math.floor(rnd() * 4)]);
    const a = g(); const b = g(); const p = D.matchSequences(a, b);
    let pi = -1; let pj = -1; for (const [i, j] of p) { assert.ok(i > pi && j > pj && a[i] === b[j]); pi = i; pj = j; }
    assert.equal(p.length, lcsLen(a, b));
  }
});

test('matchSequences gives up gracefully past maxD', () => {
  const a = Array.from({ length: 50 }, (_, i) => 'a' + i); const b = Array.from({ length: 50 }, (_, i) => 'b' + i);
  assert.deepEqual(D.matchSequences(['s', ...a, 'e'], ['s', ...b, 'e'], { maxD: 3 }), [[0, 0], [51, 51]]);
  assert.deepEqual(D.matchSequences([], ['x']), []);
});

test('AT-016 identical files produce zero differences', () => {
  const r = D.diffLines('a\nb\n', 'a\nb\n'); assert.equal(D.diffStats(r.hunks).changes, 0);
});

test('AT-017/018 added and deleted lines are identified', () => {
  const add = D.diffLines('a\nc', 'a\nb\nc'); assert.deepEqual(add.hunks.find((h) => h.type !== 'equal'), { type: 'insert', aStart: 1, aEnd: 1, bStart: 1, bEnd: 2 });
  const del = D.diffLines('a\nb\nc', 'a\nc'); assert.equal(del.hunks.find((h) => h.type !== 'equal').type, 'delete');
  const st = D.diffStats(D.diffLines('a\nb\nc', 'a\nB\nc\nd\ne').hunks); assert.deepEqual(st, { added: 2, deleted: 0, modified: 1, changes: 2 });
  assert.deepEqual(D.diffStats(D.diffLines('a\nb\nc', 'a').hunks), { added: 0, deleted: 2, modified: 0, changes: 1 });
});

test('AT-019/020 word-level and character-level changes', () => {
  assert.deepEqual(D.diffInline('the quick fox', 'the slow fox'), [{ type: 'equal', text: 'the ' }, { type: 'del', text: 'quick' }, { type: 'ins', text: 'slow' }, { type: 'equal', text: ' fox' }]);
  assert.deepEqual(D.diffInline('cat', 'cut', { mode: 'char' }), [{ type: 'equal', text: 'c' }, { type: 'del', text: 'a' }, { type: 'ins', text: 'u' }, { type: 'equal', text: 't' }]);
  assert.deepEqual(D.diffInline('Abc', 'abc', { ignoreCase: true }), [{ type: 'equal', text: 'abc' }]);
  assert.deepEqual(D.diffInline('', ''), []);
});

test('AT-021/022 ignore whitespace and case; FR-DIFF-015/017 blank lines and line endings', () => {
  assert.equal(D.diffStats(D.diffLines('a  b\n', 'a b\n', { ignoreWhitespace: true }).hunks).changes, 0);
  assert.equal(D.diffStats(D.diffLines('ABC', 'abc', { ignoreCase: true }).hunks).changes, 0);
  assert.equal(D.diffStats(D.diffLines('ABC', 'abc').hunks).changes, 1);
  assert.equal(D.diffStats(D.diffLines('a\n\n\nb', 'a\nb\n\n', { ignoreBlank: true }).hunks).changes, 0);
  assert.equal(D.diffStats(D.diffLines('a\n\nb', 'a\nx\nb', { ignoreBlank: true }).hunks).changes, 1);
  assert.equal(D.diffStats(D.diffLines('a\r\nb', 'a\nb', { ignoreEol: false }).hunks).changes, 1);
  assert.equal(D.diffStats(D.diffLines('a\r\nb', 'a\nb').hunks).changes, 0);
});

test('FR-DIFF-027 HTML report with collapsed context and escaping', () => {
  const a = Array.from({ length: 30 }, (_, i) => 'line ' + i).join('\n'); const b = a.replace('line 15', 'line <15>').replace('line 2\n', '') + '\nextra';
  const html = D.htmlReport('L&R.txt', 'right', a, b, { context: 2 });
  assert.match(html, /L&amp;R\.txt/); assert.match(html, /<ins>&lt;<\/ins>15/); assert.match(html, /unchanged line/); assert.match(html, /<ins>/);
  assert.match(html, /class="add"/); assert.match(html, /class="del"/);
  const full = D.htmlReport('a', 'b', a, b, { context: -1, inline: 'char' }); assert.doesNotMatch(full, /unchanged line/);
  assert.match(D.htmlReport('a', 'b', 'x', 'x'), /0 difference/);
});

test('AT-026 folder listing comparison identifies added, missing and modified files', () => {
  const L = new Map([['a', { size: 1, hash: 'x' }], ['b', { size: 2, hash: 'y' }], ['c', { size: 3, hash: 'z' }]]);
  const R = new Map([['b', { size: 2, hash: 'y' }], ['c', { size: 3, hash: 'Z' }], ['d', { size: 1 }]]);
  assert.deepEqual(D.compareListings(L, R).map((e) => e.rel + ':' + e.status), ['a:leftOnly', 'b:same', 'c:modified', 'd:rightOnly']);
  assert.equal(D.compareListings(new Map([['b', { size: 1 }], ['a', { size: 1 }]]), new Map([['a', { size: 1 }], ['a2', { size: 1 }]]))[0].rel, 'a');
});

test('FR-DIFF-026 byte comparison accumulates across chunks', () => {
  const acc = D.compareBytes(Uint8Array.from([1, 2, 3]), Uint8Array.from([1, 9, 3]));
  D.compareBytes(Uint8Array.from([4, 5]), Uint8Array.from([0, 0]), acc);
  assert.equal(acc.diffCount, 3); assert.deepEqual(acc.diffs[0], { offset: 1, a: 2, b: 9 }); assert.equal(acc.offset, 5);
  const capped = D.compareBytes(Uint8Array.from([1, 1]), Uint8Array.from([2, 2]), { offset: 0, diffCount: 0, diffs: [], max: 1 }); assert.equal(capped.diffs.length, 1); assert.equal(capped.diffCount, 2);
  assert.equal(D.compareBytes(Uint8Array.from([1]), Uint8Array.from([])).offset, 0);
});

// ------------------------------------------------------------------ merge
const L = (s) => s.split('\n');
test('AT-027 non-conflicting changes from both sides are preserved', () => {
  const s = M.createMerge('a\nb\nc\nd\ne', 'a\nB\nc\nd\ne', 'a\nb\nc\nD\ne');
  assert.deepEqual(s.chunks.map((c) => c.type), ['stable', 'left', 'stable', 'right', 'stable']);
  assert.equal(s.resultText(), 'a\nB\nc\nD\ne'); assert.equal(s.unresolvedCount(), 0); assert.ok(s.canSave().ok);
  assert.equal(M.createMerge('a\nb', 'a\nX\nb', 'a\nX\nb').chunks[1].type, 'both');
});

test('AT-028 overlapping changes are conflicts; markers in the result; NFR-018 never silently resolved', () => {
  const s = M.createMerge('a\nb\nc', 'a\nX\nc', 'a\nY\nc', { labels: { left: 'mine', right: 'theirs' } });
  assert.deepEqual(s.conflictIndexes(), [1]);
  assert.equal(s.resultText(), 'a\n<<<<<<< mine\nX\n||||||| base\nb\n=======\nY\n>>>>>>> theirs\nc');
  assert.deepEqual(s.canSave(), { ok: false, reason: '1 unresolved conflict(s)' });
});

test('AT-029..034 accept left/right/both, manual edits, zero unresolved, undo', () => {
  const s = M.createMerge('a\nb\nc', 'a\nX\nc', 'a\nY\nc');
  assert.ok(s.resolve(1, 'left')); assert.equal(s.resultText(), 'a\nX\nc'); assert.equal(s.unresolvedCount(), 0);
  s.resolve(1, 'right'); assert.equal(s.resultText(), 'a\nY\nc');
  s.resolve(1, 'both'); assert.equal(s.resultText(), 'a\nX\nY\nc');
  s.resolve(1, 'bothRL'); assert.equal(s.resultText(), 'a\nY\nX\nc');
  s.resolve(1, 'base'); assert.equal(s.resultText(), 'a\nb\nc');
  s.resolve(1, 'manual', ['hand', 'made']); assert.equal(s.resultText('\r\n'), 'a\r\nhand\r\nmade\r\nc'); assert.ok(s.canSave().ok);
  assert.deepEqual(s.summary(), { stable: 2, autoMerged: 0, conflicts: 1, unresolved: 0, left: 0, right: 0, both: 0, base: 0, manual: 1 });
  assert.ok(s.undo()); assert.equal(s.resultText(), 'a\nb\nc'); while (s.undo()); assert.equal(s.unresolvedCount(), 1); assert.equal(s.undo(), false);
  assert.equal(s.resolve(0, 'left'), false); assert.equal(s.resolve(99, 'left'), false);
});

test('manual text that keeps markers blocks saving; summary counts decisions', () => {
  const s = M.createMerge('a', 'b', 'c'); s.resolve(0, 'manual', ['<<<<<<< x', 'b']);
  assert.match(s.canSave().reason, /marker/);
  const t = M.createMerge('1\n2\n3\n4', 'L\n2\n3\nL4', 'R\n2\n3\nR4'); t.resolve(0, 'left'); t.resolve(2, 'bothRL');
  const sm = t.summary(); assert.equal(sm.left, 1); assert.equal(sm.both, 1);
});

test('FR-MRG-008/009 accept all and reject all are single undo steps; onlyUnresolved', () => {
  const s = M.createMerge('1\n2\n3\n4\n5', 'L1\n2\n3\n4\nL5', 'R1\n2\n3\n4\n5', { autoMerge: true });
  assert.equal(s.resolveAll('right', { onlyUnresolved: true }), 1);
  assert.equal(s.resolveAll('left'), 2); assert.equal(s.resultText(), 'L1\n2\n3\n4\nL5');
  s.resolveAll('base'); assert.equal(s.resultText(), '1\n2\n3\n4\n5');
  s.undo(); assert.equal(s.resultText(), 'L1\n2\n3\n4\nL5');
  assert.equal(M.createMerge('a', 'a', 'a').resolveAll('left'), 0);
});

test('autoMerge off leaves one-sided changes pending; navigation wraps', () => {
  const s = M.createMerge('1\n2\n3\n4\n5', 'L1\n2\n3\n4\n5', '1\n2\n3\n4\nR5', { autoMerge: false });
  assert.equal(s.unresolvedCount(), 2); assert.deepEqual(s.changeIndexes(), [0, 2]);
  assert.equal(s.next(0, s.changeIndexes()), 2); assert.equal(s.next(2, s.changeIndexes()), 0);
  assert.equal(s.prev(0, s.changeIndexes()), 2); assert.equal(s.prev(2, s.changeIndexes()), 0);
  assert.equal(s.next(-1), -1); assert.equal(s.prev(5), -1);
  assert.equal(s.summary().unresolved, 2);
});

test('FR-MRG-001 two-way merge treats every difference as a decision', () => {
  const s = M.createMerge(null, 'a\nb\nc', 'a\nc\nd');
  assert.equal(s.threeWay, false); assert.deepEqual(s.chunks.map((c) => c.type), ['stable', 'conflict', 'stable', 'conflict']);
  assert.equal(s.resultText(), 'a\n<<<<<<< left\nb\n=======\n>>>>>>> right\nc\n<<<<<<< left\n=======\nd\n>>>>>>> right');
  s.resolve(1, 'left'); s.resolve(3, 'right'); assert.equal(s.resultText(), 'a\nb\nc\nd');
  assert.deepEqual(M.merge2(L('x\ny'), L('x\ny')).map((c) => c.type), ['stable']);
  assert.equal(M.createMerge(null, 'a', 'a').chunks.length, 1);
});

test('merge3 ignoreWhitespace and empty inputs', () => {
  assert.deepEqual(M.merge3(['a '], ['a'], ['a  '], { ignoreWhitespace: true }).map((c) => c.type), ['stable']);
  assert.deepEqual(M.merge3([], ['x'], ['y']).map((c) => c.type), ['conflict']);
  assert.deepEqual(M.merge3([], [], []), []);
  assert.deepEqual(M.merge3(['a', 'b'], ['a', 'b', 'c'], ['a', 'b']).map((c) => c.type), ['stable', 'left']);
});

test('FR-MRG-022 conflict markers: detect, parse (merge and diff3 styles), strip', () => {
  const txt = 'x\n<<<<<<< HEAD\nmine\n||||||| base\norig\n=======\ntheirs\n>>>>>>> feat\ny\n';
  assert.ok(M.hasConflictMarkers(txt)); assert.equal(M.hasConflictMarkers('<<<<<<< only'), false);
  const c = M.parseConflictMarkers(txt);
  assert.deepEqual(c.map((x) => x.type), ['stable', 'conflict', 'stable']);
  assert.deepEqual([c[1].left, c[1].base, c[1].right, c[1].leftLabel, c[1].rightLabel, c[1].hasBase], [['mine'], ['orig'], ['theirs'], 'HEAD', 'feat', true]);
  assert.equal(M.stripConflictMarkers(txt, 'right'), 'x\ntheirs\ny\n');
  assert.equal(M.stripConflictMarkers(txt, 'both'), 'x\nmine\ntheirs\ny\n');
  assert.equal(M.stripConflictMarkers(txt, 'base'), 'x\norig\ny\n');
  assert.equal(M.stripConflictMarkers('<<<<<<<\r\na\r\n=======\r\nb\r\n>>>>>>>', 'left'), 'a');
  const two = M.parseConflictMarkers('<<<<<<< a\n1\n=======\n2\n>>>>>>> b'); assert.equal(two[0].twoWay, true);
  assert.throws(() => M.parseConflictMarkers('<<<<<<< a\n1\n=======\n2'), /Unterminated conflict block starting at line 1/);
  const sess = new M.MergeSession(M.parseConflictMarkers(txt), { threeWay: true, autoMerge: false });
  assert.match(sess.resultText(), /\|\|\|\|\|\|\| base/);
  const sess2 = new M.MergeSession(two, { threeWay: true }); assert.doesNotMatch(sess2.resultText(), /\|\|\|\|/);
});

// ------------------------------------------------------------------ review findings (second-model code review)
test('review: missing final newline is a difference; blank-only gaps are their own hunk', () => {
  assert.equal(D.diffStats(D.diffLines('a', 'a\n').hunks).changes, 1);
  assert.equal(D.diffStats(D.diffLines('a\n', 'a').hunks).changes, 1);
  assert.equal(D.diffStats(D.diffLines('a\r\n', 'a\n').hunks).changes, 0);
  const h = D.diffLines('x\n\ny', 'x\ny', { ignoreBlank: true }).hunks; assert.deepEqual(h.map((x) => x.type), ['equal', 'blank', 'equal']);
  assert.doesNotMatch(D.htmlReport('a', 'b', 'x\n\ny', 'x\ny', { ignoreBlank: true, context: -1 }), /undefined/);
});

test('review: large edit distance falls back to unique-line anchors, not one block', () => {
  const a = []; const b = []; for (let i = 0; i < 6000; i++) { a.push('L' + i); b.push(i % 2 ? 'X' + i : 'L' + i); }
  const st = D.diffStats(D.diffLines(a.join('\n'), b.join('\n')).hunks); assert.equal(st.modified, 3000); assert.equal(st.changes, 3000);
  assert.deepEqual(D.matchSequences(['s', 'a', 'b', 'e'], ['s', 'c', 'd', 'e'], { maxD: 0 }), [[0, 0], [3, 3]]); // no anchors in the middle
  assert.equal(D.matchSequences(['u', 'p', 'v'], ['v', 'q', 'u'], { maxD: 0 }).length, 1); // crossing anchors: only one can be kept
});

test('review: merge keeps CRLF and the final newline; big chunks do not overflow the stack; decisions validated', () => {
  assert.equal(M.createMerge('a\r\nb\r\n', 'a\r\nB\r\n', 'a\r\nb\r\n').resultText(), 'a\r\nB\r\n');
  assert.equal(M.createMerge(null, 'a\rb', 'a\rb').resultText(), 'a\rb');
  assert.equal(M.createMerge('', '', '').resultText(), '');
  const big = Array.from({ length: 300000 }, (_, i) => 'x' + i); const s = new M.MergeSession(M.merge2(big, []), { threeWay: false });
  s.resolveAll('left'); assert.equal(s.layout().lines.length, 300000);
  const t = M.createMerge('a', 'b', 'c');
  assert.throws(() => t.resolve(0, 'bogus'), /Invalid merge decision/); assert.throws(() => t.resolve(0, 'manual'), /Invalid merge decision/);
  assert.throws(() => t.resolveAll('manual'), /Invalid merge decision/); assert.throws(() => M.stripConflictMarkers('x', 'oops'), /Invalid side/);
  t.resolve(0, 'left'); t.dirty = false; t.undo(); assert.equal(t.dirty, true);
  const f = M.fromConflictMarkers('x\r\n<<<<<<< a\r\n1\r\n=======\r\n2\r\n>>>>>>> b\r\n');
  assert.equal(f.threeWay, false); f.resolve(1, 'right'); assert.equal(f.resultText(), 'x\r\n2\r\n');
  assert.equal(M.fromConflictMarkers('<<<<<<< a\n1\n||||||| b\n0\n=======\n2\n>>>>>>> c').threeWay, true);
});
