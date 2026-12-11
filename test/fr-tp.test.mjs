// Unit tests: FR-TP-015 document classes, FR-TP-018 paragraphs, FR-TP-019 transpose.
import test from 'node:test';
import assert from 'node:assert/strict';
import * as T from '../src/core/textTools.mjs';
import { matchDocClass, classOptions } from '../src/core/docClass.mjs';

test('FR-TP-019 transpose characters', () => {
  assert.deepEqual(T.transposeChars('abc', 2), { line: 'bac', col: 3 });
  assert.deepEqual(T.transposeChars('abc', 4), { line: 'acb', col: 4 }); // at line end: last two
  assert.deepEqual(T.transposeChars('a😀b', 2), { line: '😀ab', col: 4 }); // surrogate pairs stay whole
  assert.equal(T.transposeChars('ab', 1), null); assert.equal(T.transposeChars('a', 2), null); assert.equal(T.transposeChars('ab', 0), null);
  assert.deepEqual(T.transposeChars('e\u0301x', 4), { line: 'xe\u0301', col: 4 }); // combining accent stays with its letter
});

test('FR-TP-019 transpose words', () => {
  assert.deepEqual(T.transposeWords('one two three', 2), { line: 'two one three', col: 8 });
  assert.deepEqual(T.transposeWords('one two three', 14), { line: 'one three two', col: 14 }); // last word swaps with previous
  assert.deepEqual(T.transposeWords('one, two', 6), { line: 'two, one', col: 9 }); // punctuation stays
  assert.deepEqual(T.transposeWords('  a b', 1), { line: '  b a', col: 6 }); // cursor before first word
  assert.equal(T.transposeWords('single', 3), null);
});

test('FR-TP-018 reflow paragraphs keeps prefixes and blank lines', () => {
  assert.equal(T.reflowParagraphs('// aaa bbb ccc ddd eee\n// fff ggg\n\nhello world foo bar', 12), '// aaa bbb\n// ccc ddd\n// eee fff\n// ggg\n\nhello world\nfoo bar');
  assert.equal(T.reflowParagraphs('  * one two\n  * three', 80), '  * one two three');
  assert.equal(T.reflowParagraphs('averyveryverylongword x', 5), 'averyveryverylongword\nx');
  assert.equal(T.reflowParagraphs('a\r\nb', 80), 'a b');
  assert.equal(T.reflowParagraphs('a b c\r\nd', 3), 'a b\r\nc d');
  assert.equal(T.reflowParagraphs('\n\n', 10), '\n\n');
  assert.equal(T.reflowParagraphs('x'), 'x');
});

test('FR-TP-018 reflow keeps list items, comment delimiters, headings and code blocks intact', () => {
  assert.equal(T.reflowParagraphs('/**\n * hello world foo\n * bar baz\n */', 12), '/**\n * hello\n * world foo\n * bar baz\n */');
  assert.equal(T.reflowParagraphs('**bold** x\n*it* y'), '**bold** x *it* y');
  assert.equal(T.reflowParagraphs('- one two three four\n- five six', 12), '- one two\n  three four\n- five six');
  assert.equal(T.reflowParagraphs('1. one two three four\n   five\n2. next', 12), '1. one two\n   three\n   four five\n2. next');
  assert.equal(T.reflowParagraphs('# Title\nbody text here'), '# Title\nbody text here');
  assert.equal(T.reflowParagraphs('//\n// hi\n//\n// there'), '//\n// hi\n//\n// there');
  assert.equal(T.reflowParagraphs('a\n    indented code\nb'), 'a\n    indented code\nb');
  assert.equal(T.reflowParagraphs('\tfoo bar', 8), '\tfoo\n\tbar'); // a tab counts to the next tab stop
});

test('FR-TP-018 join paragraph lines', () => {
  assert.equal(T.joinParagraphs('// a\n// b\n\n- x\n  y\n- z'), '// a b\n\n- x y\n- z');
  assert.equal(T.joinParagraphs('a\nb\nc\n\n\nd\ne'), 'a b c\n\n\nd e');
  assert.equal(T.joinParagraphs('a  \r\n\r\nb'), 'a\r\n\r\nb');
});

test('FR-TP-015 document classes match by name or path pattern', () => {
  const classes = [{ name: 'Py', patterns: ['*.py'] }, { name: 'Mk', patterns: ['src/Makefile'] }, { name: 'Q', patterns: ['a.p?'] }, { name: 'none' }];
  assert.equal(matchDocClass('C:\\x\\Y.PY', classes).name, 'Py');
  assert.equal(matchDocClass('/p/src/Makefile', classes).name, 'Mk');
  assert.equal(matchDocClass('/p/other/Makefile', classes), null);
  assert.equal(matchDocClass('/p/a.pl', classes).name, 'Q');
  assert.equal(matchDocClass('/p/a.txt', classes), null);
  assert.equal(matchDocClass(null, classes), null); assert.equal(matchDocClass('/a.py', null), null);
  assert.equal(matchDocClass('/r/Makefile', [{ name: 'abs', patterns: ['/r/Makefile'] }]).name, 'abs');
  const g = [{ name: 'd', patterns: ['docs/**'] }, { name: 't', patterns: ['**/*.ts'] }, { name: 'b', patterns: ['*.{js,mjs}'] }, { name: 'u', patterns: ['{x'] }];
  assert.equal(matchDocClass('/p/docs/a/b.md', g).name, 'd'); assert.equal(matchDocClass('x.ts', g).name, 't'); assert.equal(matchDocClass('/a/x.mjs', g).name, 'b');
  assert.equal(matchDocClass('/a/X.MJS', g, { ignoreCase: false }), null); assert.equal(matchDocClass('/a/x', g).name, 'u'); // unclosed brace is closed
});

test('FR-TP-015 class options are validated', () => {
  assert.deepEqual(classOptions({ tabSize: 2, insertSpaces: false, wordWrap: 'on', trimTrailingWhitespace: true, eol: 'CRLF', encoding: 'utf16le' }), { tabSize: 2, insertSpaces: false, wordWrap: 'on', trimTrailingWhitespace: true, eol: 'CRLF', encoding: 'utf16le' });
  assert.deepEqual(classOptions({ tabSize: 99, insertSpaces: 'yes', wordWrap: 'bad', eol: 'CR', encoding: '' }), {});
  assert.deepEqual(classOptions(null), {});
});
