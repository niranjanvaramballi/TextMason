// Terminal links and shell-announced folders (src/core/termlinks.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import { findTermLinks, resolveTermPath, osc7Path } from '../src/core/termlinks.mjs';

test('terminal links: path:line:col, path(line,col), Python tracebacks; URLs and times ignored', () => {
  const l = findTermLinks('src/a.js:12:5 x  C:\\p\\b.cs(3,7): error  File "/x/y.py", line 9  https://h.io:8080/z 12:30:45 Makefile:3 note:4');
  assert.deepEqual(l.map((x) => [x.file, x.line, x.column]), [['src/a.js', 12, 5], ['C:\\p\\b.cs', 3, 7], ['/x/y.py', 9, 1]]);
  assert.deepEqual(findTermLinks('  at f (./lib/m.mjs:4)').map((x) => [x.start, x.end, x.text]), [[8, 21, './lib/m.mjs:4']]);
  assert.deepEqual(findTermLinks('File "a/b.py", line 2 b.py:3'), [{ start: 0, end: 21, text: 'File "a/b.py", line 2', file: 'a/b.py', line: 2, column: 1 }, { start: 22, end: 28, text: 'b.py:3', file: 'b.py', line: 3, column: 1 }]);
  assert.deepEqual(findTermLinks('main.c(10)').map((x) => x.line), [10]);
  assert.deepEqual(findTermLinks('File "q.py", line 5').length, 1);
});

test('resolveTermPath joins relative paths to the terminal folder', () => {
  assert.equal(resolveTermPath('src/a.js', { cwd: '/w/', windows: false }), '/w/src/a.js');
  assert.equal(resolveTermPath('./a.js', { cwd: 'C:\\w', windows: true }), 'C:\\w\\a.js');
  assert.equal(resolveTermPath('/abs/a', { cwd: '/w', windows: false }), '/abs/a');
  assert.equal(resolveTermPath('D:/x.c', { windows: true }), 'D:/x.c');
  assert.equal(resolveTermPath('\\\\srv\\x.c', { windows: true }), '\\\\srv\\x.c');
  assert.equal(resolveTermPath('~/n.txt', { home: '/home/u', windows: false }), '/home/u/n.txt');
  assert.equal(resolveTermPath('~/n.txt', { windows: false }), null);
  assert.equal(resolveTermPath('a.js', { windows: false }), null);
});

test('osc7Path decodes shell-announced folders', () => {
  assert.equal(osc7Path('file://host/home/u/my%20dir'), '/home/u/my dir');
  assert.equal(osc7Path('file:///C:/work'), 'C:/work');
  assert.equal(osc7Path('file://h/%E0%A4%A'), null);
  assert.equal(osc7Path('http://x/y'), null);
});

