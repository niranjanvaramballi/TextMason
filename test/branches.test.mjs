// Additional unit tests: edge cases and branches of the core modules, plus regression tests (BUG-xxx).
import test from 'node:test';
import assert from 'node:assert/strict';
import * as T from '../src/core/textTools.mjs';
import * as Enc from '../src/core/encoding.mjs';
import { parseJava, JavaIndex, resolveType, resolveJavaSymbol, findLocalDeclaration } from '../src/core/javaSymbols.mjs';
import { compileMonarch, compileLanguageConfiguration, foldingRanges, validateUdl } from '../src/core/udl.mjs';
import { expandArgs, splitCommandLine, parseOutputLine, DEFAULT_TOOLS } from '../src/core/tooling.mjs';
import { outline, outlineLanguages } from '../src/core/outline.mjs';
import { MacroRecorder, playMacro, describeStep, NON_RECORDABLE } from '../src/core/macro.mjs';
import { renderMarkdown } from '../src/core/markdown.mjs';
import { parseEditorConfig, ecGlobToRegExp, resolveEditorConfig } from '../src/core/editorconfig.mjs';
import { globToRegExp, parseGitignore } from '../src/indexer/globs.mjs';
import { stripJsonComments } from '../src/core/jsonc.mjs';

test('BUG-004 regression: regex replace honours lookbehind, anchors, named groups, $&, $$, \\1, case escapes', () => {
  assert.equal(T.replaceAllText('cab ab', /(?<=a)b/g, 'X').text, 'caX aX');
  assert.equal(T.replaceAllText('a\nb', /^/gm, '> ').text, '> a\n> b');
  assert.equal(T.replaceAllText('foo bar', /\bba/g, 'BA').text, 'foo BAr');
  assert.equal(T.replaceAllText('foo bar', /(?<x>\w+) (\w+)/g, '$2 $<x> \\U$1\\E $& $$ \\2').text, 'bar foo FOO foo bar $ bar');
  assert.equal(T.replaceAllText('ab', /(a)(b)/g, '$12|$3|\\n|\\t|\\r|\\\\|\\u$2|\\Lx\\E').text, 'a2|$3|\n|\t|\r|\\|B|x');
  const r = T.replaceAllText('x1x2', /x/g, 'y'); assert.deepEqual(r, { text: 'y1y2', count: 2 });
  assert.equal(T.expandReplacement('a\\tb', ['m'], { regex: false, extended: true }), 'a\tb');
  assert.equal(T.expandReplacement('$1', ['m'], { regex: false }), '$1');
  assert.equal(T.expandReplacement('$<missing>|$9|$', ['m'], {}), '|$9|$');
});
test('textTools: remaining transforms and options', () => {
  assert.equal(T.shuffleLines('a\nb\nc', () => 0), 'b\nc\na');
  assert.equal(T.splitLinesAt('the quick brown fox jumps', 10), 'the quick\nbrown fox\njumps');
  assert.equal(T.splitLinesAt('short', 10), 'short');
  assert.equal(T.spacesToTabs('a       b', 4, { leadingOnly: false }), 'a\t\tb');
  assert.equal(T.spacesToTabs('ab  cd', 4, { leadingOnly: false }), 'ab\tcd');
  assert.equal(T.deleteBlankLines('a\n \nb', { whitespaceOnly: false }), 'a\n \nb');
  assert.equal(T.removeDuplicateLines('A\na\nB', { caseSensitive: false }), 'A\nB');
  assert.equal(T.trimLeading('  a\n\tb'), 'a\nb'); assert.equal(T.trimBoth(' a '), 'a');
  assert.equal(T.sortLines('b\nA\na', { caseSensitive: true }), 'A\na\nb');
  assert.equal(T.sortLines('10\nx\n2\ny', { numeric: true }), '2\n10\nx\ny');
  assert.equal(T.sortLines('10\n2', { numeric: true, descending: true }), '10\n2');
  assert.equal(T.sortLines('b,1\na,1', { keys: [{ type: 'field', delimiter: ',', index: 2 }, { type: 'field', index: 1 }] }), 'a,1\nb,1');
  assert.equal(T.sortLines('a\rb', {}), 'a\rb'); assert.equal(T.sortLines('B\nb\na\na', { unique: true, caseSensitive: true }), 'B\na\nb', 'code-point order when case sensitive');
  assert.equal(T.urlEncodeSelective('a b/c'), 'a%20b/c'); assert.equal(T.urlDecode('a+b%21'), 'a b!');
  assert.equal(T.htmlDecode('&nbsp;&unknown;&AMP;'), '\u00a0&unknown;&');
  assert.equal(T.jsonMinify('{ "a" : [ 1 ] }'), '{"a":[1]}');
  assert.equal(T.xmlPretty('<?xml version="1.0"?><a><!-- c --><b x="1">t</b></a>'), '<?xml version="1.0"?>\n<a>\n  <!-- c -->\n  <b x="1">t</b>\n</a>');
  assert.equal(T.alignOn('no token here', '='), 'no token here');
  assert.equal(T.alignOn('a=1\nnone\nbb=2'), 'a  = 1\nnone\nbb = 2');
  assert.deepEqual(T.columnSequence(2, { start: -1, step: 1 }), ['-1', '0']);
  assert.deepEqual(T.columnSequence(2, { text: 'x' }), ['x', 'x']);
  assert.deepEqual(T.columnSequence(1, { start: 10, radix: 16, uppercase: false, prefix: '0x' }), ['0xa']);
  assert.deepEqual(T.selectLinesMatching('a\nb', 'b'), [2]);
  assert.equal(T.pickLines('a\r\nb\r\nc', [1, 3]), 'a\r\nc');
  assert.equal(T.detectEol('abc'), null); assert.equal(T.detectEol('a\nb\r\nc\n'), 'LF');
  assert.equal(T.convertEol('a\nb', 'CRLF'), 'a\r\nb'); assert.equal(T.convertEol('a\nb', 'CR'), 'a\rb');
  assert.equal(T.applyCaseEscapes('plain'), 'plain'); assert.equal(T.applyCaseEscapes('\\LABC\\E\\lX'), 'abcx');
  assert.equal(T.unescapeExtended('\\r\\0\\\\\\u0041'), '\r\0\\A');
  assert.equal(T.joinLines('a  \n  b'), 'ab');
});
test('encoding: UTF-16 BE/LE detection, BOM variants, labels, truncated UTF-8, invalid sequences', () => {
  const be = Buffer.from('hi there!', 'utf16le'); for (let i = 0; i < be.length; i += 2) { const t = be[i]; be[i] = be[i + 1]; be[i + 1] = t; }
  assert.equal(Enc.detectEncoding(be), 'utf16be');
  assert.equal(Enc.detectEncoding(Buffer.from('hi there!', 'utf16le')), 'utf16le');
  const bebom = Enc.encode('Hé', 'utf16be'); assert.deepEqual([...bebom.subarray(0, 2)], [0xfe, 0xff]); assert.equal(Enc.decode(bebom).text, 'Hé');
  assert.equal(Enc.encodingLabel('utf8'), 'UTF-8'); assert.equal(Enc.encodingLabel('xyz'), 'xyz');
  assert.equal(Enc.isValidUtf8(Buffer.from([0xe2, 0x82])), false); assert.equal(Enc.isValidUtf8(Buffer.from([0xe2, 0x82]), true), true);
  for (const bad of [[0xc0, 0x80], [0xe0, 0x80, 0x80], [0xed, 0xa0, 0x80], [0xf0, 0x80, 0x80, 0x80], [0xf4, 0x90, 0x80, 0x80], [0xff], [0xc3, 0x28]]) assert.equal(Enc.isValidUtf8(Buffer.from(bad)), false, JSON.stringify(bad));
  assert.equal(Enc.isValidUtf8(Buffer.from('😀', 'utf8')), true);
  assert.equal(Enc.detectEncoding(Buffer.from([0x41, 0x0])), 'utf8'); assert.equal(Enc.isBinary(Buffer.from([0xef, 0xbb, 0xbf, 0])), false);
  assert.deepEqual(Enc.unrepresentable('✓✓✓', 'windows1252', 1), ['✓']); assert.deepEqual(Enc.unrepresentable('✓', 'utf16le'), []);
  assert.equal(Enc.encodingExists('utf8bom'), true); assert.equal(Enc.encodingExists('nope'), false);
  assert.equal(Enc.decode(Buffer.from([0xef, 0xbb, 0xbf, 0x41]), 'utf8').encoding, 'utf8bom');
});
test('javaSymbols: edge cases (annotations, records, static/wildcard nested imports, this/super, generics, var)', () => {
  const src = `package a;
import b.Outer.*;
import static b.Util.helper;
@interface Marker { String value(); }
public record Point(int x, int y) { Point { } int sum() { return x + y; } }
class Holder<T extends Comparable<T>> {
  private java.util.Map<String, java.util.List<T>> map;
  Holder() { this(1); }
  Holder(int n) { super(); }
  @Override public String toString() { return this.name(); }
  String name() { var v = new Point(1, 2); for (Point p : list) { p.sum(); } return null; }
  int[] arr = new int[3], second;
}
enum E { A, B(1) { void f() {} }; E() {} E(int i) {} }`;
  const info = parseJava(src);
  assert.deepEqual(info.types.map((t) => `${t.kind}:${t.qualified}`), ['annotation:Marker', 'record:Point', 'class:Holder', 'enum:E']);
  const names = info.members.map((m) => `${m.kind}:${m.name}`);
  for (const n of ['method:value', 'method:sum', 'constructor:Holder', 'method:toString', 'method:name', 'field:map', 'field:arr', 'field:second', 'enumConstant:A', 'enumConstant:B']) assert.ok(names.includes(n), n + ' / ' + names);
  assert.ok(info.imports.some((i) => i.static && i.name === 'b.Util.helper'));
  const ix = new JavaIndex(); ix.update('/a/A.java', src); ix.update('/b/Outer.java', 'package b;\npublic class Outer { public static class Inner {} }');
  ix.update('/c/Other.java', 'package c;\nclass Point {}'); ix.update('/bad.java', null);
  const ctx = { file: '/a/A.java', info };
  assert.equal(resolveType('Inner', ctx, ix)[0].qualified, 'Outer.Inner', 'wildcard import of nested types');
  assert.equal(resolveType('Point', ctx, ix)[0].file, '/a/A.java');
  assert.equal(resolveType('Outer.Inner', { file: '/x.java', info: parseJava('package z;') }, ix)[0].qualified, 'Outer.Inner');
  assert.equal(resolveType('Nope', ctx, ix).length, 0);
  assert.equal(resolveJavaSymbol({ file: '/a/A.java', src, word: 'name', qualifier: 'this', offset: 0 }, ix)[0].kind, 'method');
  assert.equal(resolveJavaSymbol({ file: '/a/A.java', src, word: 'sum', qualifier: 'p', offset: src.indexOf('p.sum') }, ix)[0].name, 'sum', 'for-each variable type');
  assert.equal(resolveJavaSymbol({ file: '/a/A.java', src, word: 'Inner', qualifier: 'Outer', offset: 0 }, ix)[0].qualified, 'Outer.Inner');
  assert.equal(resolveJavaSymbol({ file: '/a/A.java', src, word: 'sum', qualifier: 'v', offset: src.indexOf('for (') }, ix)[0].owner, 'Point', 'BUG-005 regression: var x = new Point() resolves');
  assert.equal(findLocalDeclaration('var q = (Foo) obj; q', 'q').type, 'Foo'); assert.equal(findLocalDeclaration('var q = make(); q', 'q').type, 'var');
  assert.equal(findLocalDeclaration('int x;', 'y'), null);
  // member of a type defined in a file not yet indexed (readFile fallback)
  const ix2 = new JavaIndex(); ix2.update('/q/Svc.java', 'package q; public class Svc {}'); ix2.files.delete('/q/Svc.java');
  const r = resolveJavaSymbol({ file: '/m.java', src: 'package q; class M { Svc s; void f() { s.run(); } }', word: 'run', qualifier: 's', offset: 40 }, ix2, () => 'package q; public class Svc { void run() {} }');
  assert.equal(r[0].name, 'run');
  // explicit import of type outside workspace → no guess even if same simple name exists elsewhere
  const ix3 = new JavaIndex(); ix3.update('/x/List.java', 'package x; public class List {}');
  assert.equal(resolveType('List', { file: '/a.java', info: parseJava('package a; import java.util.List;') }, ix3).length, 0);
  assert.equal(resolveType('List', { file: '/a.java', info: parseJava('package a;') }, ix3).length, 1, 'unique simple name fallback');
});
test('udl: all rule kinds, case-sensitive, no escape, validation, folding with comments', () => {
  const def = { id: 'x', name: 'X', keywords: { keyword: ['If'], type: ['int'], builtin: ['print'], constant: ['NIL'], custom: ['zz'] }, operators: ['=', '=='], lineComment: '#', blockComment: ['{-', '-}'], strings: ['"'], escape: '', numbers: { hexPrefix: '0x', binPrefix: '0b', hexSuffix: 'h', suffixes: ['L'] }, folding: [['If', 'End'], ['(', ')']], brackets: [['(', ')']] };
  const m = compileMonarch(def);
  assert.equal(m.ignoreCase, false); assert.deepEqual(m.keyword, ['If']); assert.ok(m.tokenizer.blockComment); assert.ok(m.tokenizer.str_34.length === 2, 'no escape rule');
  const kinds = m.tokenizer.root.map((r) => (typeof r[1] === 'string' ? r[1] : 'cases')); for (const k of ['comment', 'number.hex', 'number.binary', 'number', 'operator', 'cases']) assert.ok(kinds.includes(k), k);
  const cfg = compileLanguageConfiguration({ id: 'y', name: 'Y' }); assert.equal(cfg.comments.lineComment, undefined); assert.equal(cfg.brackets.length, 3);
  assert.equal(compileMonarch({ id: 'z', name: 'Z' }).tokenizer.str_39.length, 3, 'default quotes + escape');
  assert.deepEqual(foldingRanges('If a # If ignored\n (x\n )\nEnd', def), [{ start: 1, end: 4 }, { start: 2, end: 3 }]);
  assert.deepEqual(foldingRanges('text', { id: 'q', name: 'Q' }), []);
  assert.deepEqual(foldingRanges('End', def), [], 'unmatched close ignored');
  for (const bad of [null, { id: 'ok', name: 'N', blockComment: ['x'] }, { id: 'ok', name: 'N', folding: [['a']] }]) assert.ok(validateUdl(bad).length >= 1);
});
test('tooling: argument macros on POSIX paths, quoting edge cases, output patterns', () => {
  assert.equal(expandArgs('$(FileDir)|$(FileName)|$(FileExt)|$(SelText)|$(CurLineText)|$(WorkspaceDir)|$(CurWord)|$(CurCol)', { filePath: '/p/x.tar.gz', selection: 's', lineText: 'l', workspaceDir: '/w', word: 'w', column: 3 }), '/p|x.tar.gz|gz|s|l|/w|w|3');
  assert.equal(expandArgs('$(FileNameNoExt)$(FileExt)', { filePath: '/p/Makefile' }), 'Makefile');
  assert.equal(expandArgs('$(FilePath)|$(CurLine)', {}), '|');
  assert.deepEqual(splitCommandLine('a "" b'), ['a', '', 'b']); assert.deepEqual(splitCommandLine('  '), []);
  assert.deepEqual(parseOutputLine('    at foo (C:\\src\\x.js:3:9)'), { file: 'C:\\src\\x.js', line: 3, column: 9 });
  assert.deepEqual(parseOutputLine('main.c:7: warning'), { file: 'main.c', line: 7, column: 1 });
  assert.deepEqual(parseOutputLine('ERR x.py#12', '([\\w.]+)#(\\d+)'), { file: 'x.py', line: 12, column: 1 });
  assert.equal(parseOutputLine('12:30:00 build ok'), null); assert.equal(parseOutputLine('plain text'), null);
  assert.ok(DEFAULT_TOOLS.some((t) => t.action === 'filter'));
});
test('outline: every rule set produces symbols', () => {
  const samples = {
    java: 'public class A {\n  public void run(int x) {\n  }\n}', csharp: 'public class B {\n  public static void Main(string[] a) {}\n}', c: 'int main(int c) {\n}\nstruct S {', go: 'func (r *R) Do() {}\ntype T struct{}', rust: 'pub fn go() {}\nstruct S;', php: 'class C {\n public function f() {}\n}', ruby: 'class K\n  def m?\n  end\nend', kotlin: 'class K {\n  fun go() {}\n}', swift: 'struct S {\n  func f() {}\n}', dart: 'class W {\n  void build() {}\n}', markdown: '# Title\n## Sub', sql: 'CREATE TABLE users (id int);', shell: 'deploy() {\n}', powershell: 'function Get-X {}', css: '.a, .b {\n}', ini: '[section]', yaml: 'key: 1', typescript: 'export async function f() {}',
  };
  for (const [lang, src] of Object.entries(samples)) assert.ok(outline(src, lang).length >= 1, lang);
  assert.deepEqual(outline('x', 'unknown'), []); assert.ok(outlineLanguages().includes('rust'));
  assert.deepEqual(outline('if (x) {\n}', 'c').map((s) => s.name), [], 'keywords are not symbols');
});
test('macro: play N times, describe steps, coalescing rules, non-recordable commands, idle recorder', async () => {
  const r = new MacroRecorder(); r.type('ignored'); r.command('x'); assert.equal(r.steps.length, 0);
  r.start(); r.type('a\n'); r.type('b'); r.type(''); r.command('cmd', { n: 1 }); r.command('macro.play'); for (const id of NON_RECORDABLE) r.command(id);
  assert.deepEqual(r.stop(), [{ t: 'type', text: 'a\n' }, { t: 'type', text: 'b' }, { t: 'cmd', id: 'cmd', args: { n: 1 } }]);
  let n = 0; assert.equal(await playMacro([{ t: 'cmd', id: 'c' }], { exec: () => { n++; }, position: () => '', atEnd: () => false }, { times: 3 }), 3); assert.equal(n, 3);
  assert.equal(await playMacro([{ t: 'cmd', id: 'c' }], { exec: () => {}, position: () => '1', atEnd: () => true }, { untilEnd: true }), 0);
  assert.equal(await playMacro([{ t: 'cmd', id: 'c' }], { exec: () => {}, position: () => 'same', atEnd: () => false }, { untilEnd: true }), 1, 'stops when caret does not move');
  // BUG-010 regression: Home, type, Down on a document whose last line is not empty must terminate
  const doc = ['a', 'b', 'c']; let ln = 0, col = 0;
  const host = { exec: (st) => { if (st.id === 'cursorHome') col = 0; else if (st.t === 'type') { doc[ln] = st.text + doc[ln]; col = st.text.length; } else if (st.id === 'cursorDown') { if (ln < doc.length - 1) ln++; else col = doc[ln].length; } },
    position: () => `${ln + 1}:${col}`, atEnd: () => false, isLastLine: () => ln === doc.length - 1 };
  const iters = await playMacro([{ t: 'cmd', id: 'cursorHome' }, { t: 'type', text: '// ' }, { t: 'cmd', id: 'cursorDown' }], host, { untilEnd: true });
  assert.equal(iters, 3); assert.deepEqual(doc, ['// a', '// b', '// c']);
  assert.equal(describeStep({ t: 'type', text: 'a\nb' }), 'Type "a⏎b"'); assert.equal(describeStep({ t: 'cmd', id: 'x', args: { a: 1 } }), 'Command x {"a":1}');
});
test('markdown: ordered lists, images, blockquotes, hr, autolinks, emphasis, strike, wrapped list items, tilde fences', () => {
  const h = renderMarkdown('1. one\n2. two\n   continued\n\n> quote **b**\n\n---\n\n![alt](img.png "T") <https://x.y> *em* _em2_ ~~del~~ [l](http://a "t")\n\n~~~\ncode\n~~~\nline one  \nline two');
  for (const s of ['<ol><li>one</li><li>two continued</li></ol>', '<blockquote><p>quote <strong>b</strong></p></blockquote>', '<hr>', '<img src="img.png" alt="alt" title="T">', '<a href="https://x.y">', '<em>em</em>', '<em>em2</em>', '<del>del</del>', '<pre><code>code</code></pre>', 'line one<br>\nline two']) assert.ok(h.includes(s), s + '\n' + h);
  assert.ok(renderMarkdown('![x](data:image/png;base64,AA)').includes('data:image/png'));
  assert.ok(renderMarkdown('[x](vbscript:y)').includes('href="#"')); assert.equal(renderMarkdown(''), '');
});
test('editorconfig: tab indent, numeric ranges, comments, sections outside dir', () => {
  const p = parseEditorConfig('# c\nroot = true\n; c2\n[*]\nindent_style = tab\n[file{1..3}.txt]\ncharset = latin1\n[/abs/*.md]\nx = y\nbad line');
  assert.equal(p.root, true); assert.equal(p.sections.length, 3);
  assert.ok(ecGlobToRegExp('file{1..3}.txt').test('file2.txt')); assert.ok(!ecGlobToRegExp('file{1..3}.txt').test('file4.txt'));
  assert.ok(ecGlobToRegExp('[ab].c').test('a.c')); assert.ok(ecGlobToRegExp('[!ab].c').test('z.c')); assert.ok(ecGlobToRegExp('?.c').test('x.c'));
  assert.ok(ecGlobToRegExp('/abs/*.md').test('abs/r.md'));
  assert.deepEqual(resolveEditorConfig('C:\\proj\\a.py', [{ dir: 'C:\\proj', text: '[*.py]\nindent_size = 3' }]), { indent_size: '3' });
  assert.deepEqual(resolveEditorConfig('/elsewhere/a.py', [{ dir: '/proj', text: '[*.py]\nindent_size = 3' }]), { indent_size: '3' });
});
test('globs & gitignore edge cases; jsonc strings with escapes', () => {
  assert.ok(globToRegExp('./src/?.ts').test('src/a.ts')); assert.ok(globToRegExp('[ab]*.md').test('a1.md')); assert.ok(globToRegExp('[!a].md').test('b.md'));
  assert.ok(globToRegExp('a[b').test('a[b')); assert.ok(globToRegExp('**/x').test('deep/er/x')); assert.ok(globToRegExp('x\\y').test('x/y'));
  const ig = parseGitignore('# comment\n\n/dist/\nsrc/gen\n', '/r');
  assert.ok(ig('/r/dist', true)); assert.ok(!ig('/r/dist', false)); assert.ok(ig('/r/src/gen', true)); assert.ok(!ig('/outside/x', false));
  assert.deepEqual(JSON.parse(stripJsonComments('{"a":"q\\"//not","b":1/*x*/}')), { a: 'q"//not', b: 1 });
});
