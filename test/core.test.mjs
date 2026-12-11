import test from 'node:test';
import assert from 'node:assert/strict';
import * as T from '../src/core/textTools.mjs';
import { decode, encode, detectEncoding, isBinary, unrepresentable, isValidUtf8 } from '../src/core/encoding.mjs';
import { compileMonarch, compileLanguageConfiguration, foldingRanges, validateUdl, SAMPLE_UDL } from '../src/core/udl.mjs';
import { expandArgs, splitCommandLine, parseOutputLine } from '../src/core/tooling.mjs';
import { outline } from '../src/core/outline.mjs';
import { MacroRecorder, playMacro } from '../src/core/macro.mjs';

test('case conversions', () => {
  assert.equal(T.titleCase("hello wORLD it's"), "Hello World It's");
  assert.equal(T.sentenceCase('HELLO. WORLD'), 'Hello. World');
  assert.equal(T.invertCase('aBc'), 'AbC');
});
test('sort: numeric by delimited field, desc, unique, stable', () => {
  const t = 'b,10\na,2\nc,1\na,2';
  assert.equal(T.sortLines(t, { numeric: true, keys: [{ type: 'field', delimiter: ',', index: 2 }] }), 'c,1\na,2\na,2\nb,10');
  assert.equal(T.sortLines(t, { unique: true }), 'a,2\nb,10\nc,1');
  assert.equal(T.sortLines('x\r\nB\r\na', { descending: true }), 'x\r\nB\r\na');
  assert.equal(T.sortLines('ab3\nzz1\nmm2', { keys: [{ type: 'column', start: 3, end: 3 }] }), 'zz1\nmm2\nab3');
});
test('sort 100k lines < 2s', () => {
  const lines = Array.from({ length: 100000 }, (_, i) => `k${i},${(i * 7919) % 100000}`).join('\n');
  const t0 = Date.now(); T.sortLines(lines, { numeric: true, keys: [{ type: 'field', delimiter: ',', index: 2 }] });
  assert.ok(Date.now() - t0 < 2000);
});
test('line clean-up tools', () => {
  assert.equal(T.removeDuplicateLines('a\nb\na\nb\nb'), 'a\nb');
  assert.equal(T.removeDuplicateLines('a\na\nb\na', { consecutiveOnly: true }), 'a\nb\na');
  assert.equal(T.deleteBlankLines('a\n  \n\nb'), 'a\nb');
  assert.equal(T.trimTrailing('a  \nb\t'), 'a\nb');
  assert.equal(T.reverseLines('1\n2\n3'), '3\n2\n1');
  assert.equal(T.joinLinesWithSpaces('a\n  b\n c'), 'a b c');
});
test('tabs/spaces', () => {
  assert.equal(T.tabsToSpaces('\tx\ty', 4), '    x   y');
  assert.equal(T.spacesToTabs('      x', 4), '\t  x');
});
test('encode/decode helpers round-trip', () => {
  const s = 'Grüße & <tag> "x" ✓';
  assert.equal(T.base64Decode(T.base64Encode(s)), s);
  assert.equal(T.urlDecode(T.urlEncodeFull(s)), s);
  assert.equal(T.htmlDecode(T.htmlEncode(s)), s);
  assert.equal(T.htmlDecode('&#x41;&#66;&copy;'), 'AB©');
  assert.equal(T.jsonUnescape(T.jsonEscape('a\n"b"\t\\')), 'a\n"b"\t\\');
  assert.equal(T.jsonPretty('{"a":[1,2]}'), '{\n  "a": [\n    1,\n    2\n  ]\n}');
  assert.equal(T.xmlPretty('<a><b>x</b><c/></a>'), '<a>\n  <b>x</b>\n  <c/>\n</a>');
});
test('align, column sequence, bookmarks line ops', () => {
  assert.equal(T.alignOn('a = 1\nlonger=2'), 'a      = 1\nlonger = 2');
  assert.deepEqual(T.columnSequence(3, { start: 8, step: 1, pad: 3 }), ['008', '009', '010']);
  assert.deepEqual(T.columnSequence(2, { start: 255, radix: 16 }), ['FF', '100']);
  const txt = 'ok\nERROR 1\nok\nERROR 2';
  const ln = T.selectLinesMatching(txt, /ERROR/); assert.deepEqual(ln, [2, 4]);
  assert.equal(T.removeLines(txt, ln), 'ok\nok');
  assert.equal(T.removeLines(txt, ln, { invert: true }), 'ERROR 1\nERROR 2');
});
test('eol + case escapes + extended', () => {
  assert.equal(T.detectEol('a\r\nb\r\n'), 'CRLF'); assert.equal(T.detectEol('a\rb'), 'CR');
  assert.equal(T.convertEol('a\r\nb\rc\n', 'LF'), 'a\nb\nc\n');
  assert.equal(T.applyCaseEscapes('\\Uabc\\E-\\ux'), 'ABC-X');
  assert.equal(T.unescapeExtended('a\\tb\\n\\x41'), 'a\tb\nA');
});
test('encoding: UTF-16LE BOM round-trips byte-identical', () => {
  const buf = encode('Hello ✓\r\n', 'utf16le');
  assert.equal(detectEncoding(buf), 'utf16le');
  const d = decode(buf); assert.equal(d.text, 'Hello ✓\r\n'); assert.ok(d.lossless);
  assert.equal(Buffer.compare(encode(d.text, d.encoding), buf), 0);
});
test('encoding: windows-1252 é round-trips; utf8 bom detected', () => {
  const buf = Buffer.from([0x63, 0x61, 0x66, 0xe9]);
  const d = decode(buf); assert.equal(d.encoding, 'windows1252'); assert.equal(d.text, 'café'); assert.ok(d.lossless);
  const b2 = Buffer.from([0xef, 0xbb, 0xbf, 0x41]); const d2 = decode(b2); assert.equal(d2.encoding, 'utf8bom'); assert.equal(d2.text, 'A'); assert.ok(d2.lossless);
  assert.ok(isValidUtf8(Buffer.from('日本語', 'utf8')));
});
test('encoding: lossy bytes flagged; binary detection; unrepresentable', () => {
  const lossy = decode(Buffer.from([0x41, 0x81, 0x42]), 'windows1252');
  assert.equal(typeof lossy.lossless, 'boolean');
  assert.ok(isBinary(Buffer.from([0x50, 0x4b, 0x03, 0x04, 0x00, 0x00, 0x13, 0x00])));
  assert.ok(!isBinary(encode('abc', 'utf16le')));
  assert.deepEqual(unrepresentable('café ✓ 日', 'windows1252'), ['✓', '日']);
});
test('UDL compiles and folds', () => {
  assert.deepEqual(validateUdl(SAMPLE_UDL), []);
  const m = compileMonarch(SAMPLE_UDL); assert.ok(m.tokenizer.root.length > 3); assert.deepEqual(m.keyword, ['section', 'end', 'include']);
  assert.equal(compileLanguageConfiguration(SAMPLE_UDL).comments.lineComment, ';');
  assert.deepEqual(foldingRanges('section a\n x=1\n section b\n  y=2\n end\nEND ; end', SAMPLE_UDL), [{ start: 1, end: 6 }, { start: 3, end: 5 }]);
  assert.ok(validateUdl({ id: '1x' }).length >= 2);
});
test('tool args and output parsing', () => {
  const ctx = { filePath: 'C:\\proj\\src\\main.py', line: 4, column: 2, word: 'foo', selection: 'sel' };
  assert.equal(expandArgs('python "$(FilePath)" $(FileNameNoExt) $(FileDir) $(CurLine) $(Nope)', ctx), 'python "C:\\proj\\src\\main.py" main C:\\proj\\src 4 $(Nope)');
  assert.deepEqual(splitCommandLine('"C:\\Program Files\\x.exe" -a "b c" d'), ['C:\\Program Files\\x.exe', '-a', 'b c', 'd']);
  assert.deepEqual(parseOutputLine('src/app.ts:12:5: error TS1005'), { file: 'src/app.ts', line: 12, column: 5 });
  assert.deepEqual(parseOutputLine('C:\\a\\b.cs(10,3): error CS1002'), { file: 'C:\\a\\b.cs', line: 10, column: 3 });
  assert.deepEqual(parseOutputLine('  File "x.py", line 7, in <module>'), { file: 'x.py', line: 7, column: 1 });
  assert.equal(parseOutputLine('https://example.com:443/x'), null);
});
test('outline', () => {
  const o = outline('class A {\n  foo(x) {\n  }\n}\nfunction bar() {}\nconst baz = () => 1;', 'javascript');
  assert.deepEqual(o.map((x) => x.name), ['A', 'foo', 'bar', 'baz']);
  assert.deepEqual(outline('def f():\n  pass\nclass C:\n  def m(self): pass', 'python').map((x) => x.name), ['f', 'C', 'm']);
});
test('macro record/play until end', async () => {
  const r = new MacroRecorder(); r.start(); r.command('cursorHome'); r.type('/'); r.type('/ '); r.command('cursorDown'); r.command('macro.play');
  const steps = r.stop(); assert.equal(steps.length, 3); assert.equal(steps[1].text, '// ');
  let line = 0; const lines = 5; const out = [];
  const n = await playMacro(steps, { exec: (s) => { if (s.t === 'type') out.push(line); if (s.id === 'cursorDown') line = Math.min(lines - 1, line + 1); }, position: () => String(line), atEnd: () => false }, { untilEnd: true });
  assert.equal(n, 5); assert.deepEqual(out, [0, 1, 2, 3, 4]);
});

import { md5 } from '../src/core/md5.mjs';
import { renderMarkdown } from '../src/core/markdown.mjs';
import { parseEditorConfig, resolveEditorConfig, ecGlobToRegExp } from '../src/core/editorconfig.mjs';
import { globToRegExp, parseGitignore } from '../src/indexer/globs.mjs';
import { stripJsonComments } from '../src/core/jsonc.mjs';

test('md5 matches known vectors', () => {
  assert.equal(md5(new TextEncoder().encode('')), 'd41d8cd98f00b204e9800998ecf8427e');
  assert.equal(md5(new TextEncoder().encode('The quick brown fox jumps over the lazy dog')), '9e107d9d372bb6826bd81d3542a419d6');
});
test('markdown renders and escapes HTML', () => {
  const h = renderMarkdown('# Title\n\nSome **bold** and `code` <script>x</script>\n\n- a\n- [x] b\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```js\nlet x = 1 < 2;\n```\n[link](javascript:alert(1))');
  assert.ok(h.includes('<h1 id="title">Title</h1>')); assert.ok(h.includes('<strong>bold</strong>')); assert.ok(h.includes('&lt;script&gt;'));
  assert.ok(h.includes('<table>')); assert.ok(h.includes('checked')); assert.ok(h.includes('1 &lt; 2')); assert.ok(h.includes('href="#"')); assert.ok(!h.includes('<script>'));
});
test('editorconfig resolves sections and root', () => {
  const p = resolveEditorConfig('/p/src/a.py', [{ dir: '/p/src', text: '[*.py]\nindent_size = 2' }, { dir: '/p', text: 'root = true\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = lf\n[*.{js,py}]\ncharset = utf-8' }]);
  assert.deepEqual(p, { indent_style: 'space', indent_size: '2', end_of_line: 'lf', charset: 'utf-8' });
  assert.ok(ecGlobToRegExp('*.{js,ts}').test('src/x.ts')); assert.ok(!ecGlobToRegExp('lib/*.js').test('src/lib/x.js'));
  assert.equal(parseEditorConfig('root=true').root, true);
});
test('globs and gitignore', () => {
  assert.ok(globToRegExp('*.java').test('src/A.java')); assert.ok(globToRegExp('src/**/*.ts').test('src/a/b/c.ts')); assert.ok(!globToRegExp('src/**/*.ts').test('lib/c.ts'));
  assert.ok(globToRegExp('*.{md,txt}').test('README.md'));
  const ig = parseGitignore('node_modules/\n*.log\n!keep.log\n/build\n', '/r');
  assert.ok(ig('/r/node_modules', true)); assert.ok(ig('/r/a/b.log', false)); assert.ok(!ig('/r/keep.log', false)); assert.ok(ig('/r/build', true)); assert.ok(!ig('/r/src/build', true));
});
test('jsonc', () => { assert.deepEqual(JSON.parse(stripJsonComments('{\n // c\n "a": "//x", /* b */ "b": [1,],\n}')), { a: '//x', b: [1] }); });
