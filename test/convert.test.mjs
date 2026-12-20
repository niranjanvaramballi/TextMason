// Unit tests: developer utilities, Git parsers, breadcrumb symbol chain (FR-UTIL, FR-CODE-011/013/014, FR-GIT, FR-WS-009).
import test from 'node:test';
import assert from 'node:assert/strict';
import * as C from '../src/core/convert.mjs';
import * as G from '../src/core/gitParse.mjs';
import { symbolChain } from '../src/core/outline.mjs';

test('FR-UTIL-007 UUID v4 format, version and variant bits', () => {
  const u = C.uuidv4(); assert.match(u, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
  assert.equal(C.uuidv4(() => new Uint8Array(16).fill(255)), 'ffffffff-ffff-4fff-bfff-ffffffffffff');
  assert.notEqual(C.uuidv4(), C.uuidv4());
});

test('FR-UTIL-006 Unix timestamp conversion both ways', () => {
  assert.deepEqual(C.convertTimestamp('0'), { kind: 'fromUnix', unit: 's', iso: '1970-01-01T00:00:00.000Z', seconds: 0, ms: 0, text: '1970-01-01T00:00:00.000Z' });
  assert.equal(C.convertTimestamp(' 1700000000123 ').unit, 'ms');
  assert.equal(C.convertTimestamp('1700000000.5').ms, 1700000000500);
  assert.equal(C.convertTimestamp('2024-01-01T00:00:00Z').text, '1704067200');
  assert.throws(() => C.convertTimestamp('9999999999999999'), /out of range/);
  assert.throws(() => C.convertTimestamp('not a date'), /Not a timestamp/);
});

test('FR-CODE-011 JSON validation reports line and column', () => {
  assert.deepEqual(C.validateJson('{"a": [1, 2]}'), { ok: true });
  const r = C.validateJson('{\n  "a": 1,\n}'); assert.equal(r.ok, false); assert.equal(r.line, 3); assert.ok(r.message);
  const e = C.validateJson('{"a": tru}'); assert.equal(e.ok, false); assert.equal(e.line, 1);
  const end = C.validateJson('['); assert.equal(end.ok, false);
});

test('JSON validation without position info locates the error itself', () => {
  const orig = JSON.parse;
  try {
    JSON.parse = () => { throw new SyntaxError('JSON.parse: weird'); }; assert.deepEqual(C.validateJson('ab\nc'), { ok: false, line: 1, column: 1, message: 'weird' });
    JSON.parse = () => { throw new SyntaxError('Unexpected token at position 3'); }; assert.equal(C.validateJson('ab\ncd').column, 1);
  } finally { JSON.parse = orig; }
});

test('XML parser: elements, attributes, entities, CDATA, comments, PI, doctype, BOM', () => {
  const r = C.parseXml('﻿<?xml version="1.0"?><!DOCTYPE r><!-- c --><r a="1" b=\'&lt;x&gt;\'><k>&#65;&#x42;&amp;</k><e/><![CDATA[<raw>]]></r>  ');
  assert.equal(r.name, 'r'); assert.deepEqual(r.attrs, { a: '1', b: '<x>' });
  assert.equal(r.children[0].children[0], 'AB&'); assert.equal(r.children[1].name, 'e'); assert.equal(r.children[2], '<raw>');
});

test('FR-CODE-013 XML validation errors with positions', () => {
  const bad = {
    '<a><b></a>': /does not match <b>/, '</a>': /does not match any open element/, '<a>': /not closed/, '': /No root/, '<a/><b/>': /Only one root/, 'x<a/>': /Text outside/,
    '<a><!-- x</a>': /Unterminated comment/, '<a><![CDATA[x</a>': /Unterminated CDATA/, '<![CDATA[x]]><a/>': /CDATA outside/, '<?xml <a/>': /processing instruction/, '<!DOCTYPE': /Unterminated declaration/,
    '<a></a b>': /Malformed closing tag/, '<a></ >': /Malformed closing tag/, '<a></a': /Malformed closing tag/, '< a/>': /Malformed start tag/, '<a': /Unterminated start tag/, '<a x=1/>': /Malformed attribute/, '<a x="1"y="2"/>': /Malformed attribute/,
    '<a x="1" x="2"/>': /Duplicate attribute/, '<a>&bogus;</a>': /Unknown entity/, '<a>A & B</a>': /Unescaped/,
  };
  for (const [xml, re] of Object.entries(bad)) { const v = C.validateXml(xml); assert.equal(v.ok, false, xml); assert.match(v.message, re, xml); }
  assert.deepEqual(C.validateXml('<a>\n  <b>\n</a>'), { ok: false, message: 'Closing tag </a> does not match <b>', line: 3, column: 1 });
  assert.deepEqual(C.validateXml('<a/>'), { ok: true });
  const noPos = C.validateXml('<a><b></b></a>'); assert.ok(noPos.ok);
});

test('FR-UTIL-005 XML to JSON', () => {
  const j = JSON.parse(C.xmlToJson('<r id="1"><i>a</i><i>b</i><i>c</i><n x="y">t</n><e/>tail</r>'));
  assert.deepEqual(j, { r: { '@id': '1', i: ['a', 'b', 'c'], n: { '@x': 'y', '#text': 't' }, e: '', '#text': 'tail' } });
  assert.equal(C.xmlToJson('<a>x</a>', 0), '{"a":"x"}');
});

test('FR-UTIL-004 JSON to XML round trip and edge cases', () => {
  const x = C.jsonToXml('{"r":{"@id":"1 & 2","i":["a","b"],"n":{"#text":"<t>","k":null},"e":{},"v":true}}');
  assert.match(x, /<r id="1 &amp; 2">/); assert.match(x, /<i>a<\/i>\n {2}<i>b<\/i>/); assert.match(x, /&lt;t&gt;/); assert.match(x, /<k><\/k>/); assert.match(x, /<e\/>/); assert.match(x, /<v>true<\/v>/);
  assert.match(C.jsonToXml('[1,2]'), /<root>\n {2}<item>1<\/item>\n {2}<item>2<\/item>\n<\/root>/);
  assert.match(C.jsonToXml('{"a":1,"b":2}'), /<root>[\s\S]*<a>1<\/a>[\s\S]*<b>2<\/b>/);
  assert.match(C.jsonToXml('{"bad key":1,"9x":2}'), /<bad_key>1<\/bad_key>[\s\S]*<_9x>2<\/_9x>/);
  assert.match(C.jsonToXml('"str"'), /<root>str<\/root>/);
  assert.match(C.jsonToXml('{"a":[1]}'), /<root>\n {2}<a>1<\/a>/);
  assert.match(C.jsonToXml('{"n":{"@k":"v"}}'), /<n k="v"\/>/);
  assert.throws(() => C.jsonToXml('{'), SyntaxError);
});

test('FR-CODE-014 SQL formatting', () => {
  assert.equal(C.formatSql('select a.id, count(*), foo(x) from t a left join u b on a.id=b.id and b.x>1 where a.y = \'it\'\'s\' or a.z in (select id from w) group by a.id order by 1 desc limit 5; delete from t where id=1'),
    `SELECT a.id,
  COUNT(*),
  foo(x)
FROM t a
LEFT JOIN u b ON a.id = b.id
  AND b.x > 1
WHERE a.y = 'it''s'
  OR a.z IN (
  SELECT id
  FROM w
)
GROUP BY a.id
ORDER BY 1 DESC
LIMIT 5;

DELETE FROM t
WHERE id = 1
`);
  assert.equal(C.formatSql('select x -- note\nfrom t', { uppercase: false, indent: '    ' }), 'select x -- note\nfrom t\n');
  assert.equal(C.formatSql('update t set a = 1, b = 2'), 'UPDATE t\nSET a = 1,\n  b = 2\n');
  assert.equal(C.formatSql('insert into t (a, b) values (1, 2)'), 'INSERT INTO t (a, b)\nVALUES (1, 2)\n');
  assert.equal(C.formatSql('select a and b'), 'SELECT a AND b\n');
  assert.equal(C.formatSql(''), '\n');
  assert.deepEqual(C.sqlTokens('a /* c */ "q"'), ['a', ' ', '/* c */', ' ', '"q"']);
  assert.deepEqual(C.sqlTokens(''), []);
});

// ------------------------------------------------------------------ git parsers
test('FR-GIT-002 status parsing (porcelain v1 -z)', () => {
  const out = ' M a.txt\0M  b.txt\0MM c.txt\0R  new.txt\0old.txt\0?? n.txt\0UU x.java\0A  y\0!! ign\0 D gone\0\0';
  const f = G.parseStatusZ(out);
  assert.deepEqual(f.map((x) => [x.path, x.staged, x.unstaged, x.conflict, x.untracked, x.label]), [
    ['a.txt', false, true, false, false, 'modified'], ['b.txt', true, false, false, false, 'modified'], ['c.txt', true, true, false, false, 'modified'],
    ['new.txt', true, false, false, false, 'renamed'], ['n.txt', false, true, false, true, 'untracked'], ['x.java', false, false, true, false, 'conflict'],
    ['y', true, false, false, false, 'added'], ['ign', false, false, false, false, 'ignored'], ['gone', false, true, false, false, 'deleted']]);
  assert.equal(f[3].orig, 'old.txt');
  assert.equal(G.parseStatusZ('C  copy\0').at(0).orig, null);
  assert.equal(G.parseStatusZ('XY weird\0')[0].label, 'XY');
});

test('FR-GIT-006 log, name-status and branch parsing; safe revisions', () => {
  const h1 = '1'.repeat(40); const h2 = 'a'.repeat(64); // SHA-1 and SHA-256 repositories
  const log = G.parseLog([h1, 's1', 'Ann', '2024-01-01T00:00:00Z', 'fix: a', h2, 's2', 'Bob', '2024-01-02T00:00:00Z', ''].join('\0') + '\0');
  assert.deepEqual(log, [{ hash: h1, short: 's1', author: 'Ann', date: '2024-01-01T00:00:00Z', subject: 'fix: a' }, { hash: h2, short: 's2', author: 'Bob', date: '2024-01-02T00:00:00Z', subject: '' }]);
  assert.deepEqual(G.parseNameStatusZ('M\0a.txt\0R100\0old\0new\0D\0gone\0'), [{ status: 'M', orig: null, path: 'a.txt' }, { status: 'R', orig: 'old', path: 'new' }, { status: 'D', orig: null, path: 'gone' }]);
  assert.deepEqual(G.parseBranches('refs/heads/main\x1f*\nrefs/heads/feat/x\x1f \nrefs/remotes/origin/HEAD\x1f \nrefs/remotes/origin/main\x1f \n'), [
    { name: 'main', current: true, remote: false }, { name: 'feat/x', current: false, remote: false }, { name: 'origin/main', current: false, remote: true }]);
  for (const ok of ['HEAD', 'main', 'feature/x', 'HEAD~2', 'abc123^', 'v1.0', 'origin/main@{1}']) assert.ok(G.isSafeRev(ok), ok);
  for (const bad of ['', '-x', '--output=x', 'a..b', 'a b', 'a;b', '@{-1}', 'x'.repeat(300), null, 'a:b']) assert.equal(G.isSafeRev(bad), false, String(bad));
});

test('FR-WS-009 breadcrumb symbol chain', () => {
  const syms = [{ name: 'A', line: 1, indent: 0 }, { name: 'm1', line: 2, indent: 4 }, { name: 'B', line: 10, indent: 0 }, { name: 'm2', line: 11, indent: 4 }, { name: 'inner', line: 12, indent: 8 }];
  assert.deepEqual(symbolChain(syms, 13).map((s) => s.name), ['B', 'm2', 'inner']);
  assert.deepEqual(symbolChain(syms, 5).map((s) => s.name), ['A', 'm1']);
  assert.deepEqual(symbolChain(syms, 0), []);
  assert.deepEqual(symbolChain([{ name: 'x', line: 1, indent: 2 }], 3).map((s) => s.name), ['x']);
});

// ------------------------------------------------------------------ review findings (second-model code review)
test('review: SQL line comments end the line; placeholders, hex, exponents and casts stay intact', () => {
  assert.equal(C.formatSql('select a, -- pick\n b from t where a=$1 and b=:name and c=@v and d=1e5 and e=0x1F and f::int = 2'),
    'SELECT a,\n  -- pick\n  b\nFROM t\nWHERE a = $1\n  AND b = :name\n  AND c = @v\n  AND d = 1e5\n  AND e = 0x1F\n  AND f::int = 2\n');
  assert.equal(C.formatSql('select f(a, -- c\n b) from t'), 'SELECT f(a,\n  -- c\n  b)\nFROM t\n');
});

test('review: XML unicode names, DOCTYPE internal subset, char ranges, prototype keys, nesting limit', () => {
  assert.ok(C.validateXml('<café a="1"><名/></café>').ok);
  assert.ok(C.validateXml('<!DOCTYPE a [<!ELEMENT a (#PCDATA)> <!ENTITY x "y>z">]><a/>').ok);
  assert.match(C.validateXml('<!DOCTYPE a [<!ELEMENT a>').message, /Unterminated declaration/);
  const bad = C.validateXml('<a>\n&#x110000;</a>'); assert.match(bad.message, /Invalid character reference/); assert.equal(bad.line, 1);
  assert.match(C.validateXml('<a>&#0;</a>').message, /Invalid character reference/);
  assert.deepEqual(JSON.parse(C.xmlToJson('<a><constructor>1</constructor><__proto__>2</__proto__><x>1</x><x>2</x></a>')), JSON.parse('{"a":{"constructor":"1","__proto__":"2","x":["1","2"]}}'));
  assert.match(C.jsonToXml('{"名":1}'), /<名>1<\/名>/);
  const deep = '<a>'.repeat(600) + '</a>'.repeat(600); assert.throws(() => C.xmlToJson(deep), /nested too deeply/);
});

test('review: git revision and status edge cases', () => {
  for (const bad of ['^main', '/etc']) assert.equal(G.isSafeRev(bad), false, bad);
  assert.ok(G.isSafeRev('fonctionnalité'));
  assert.deepEqual(G.parseStatusZ('## main\0!! ign\0').map((f) => [f.path, f.unstaged]), [['ign', false]]);
  assert.deepEqual(G.parseBranches('(HEAD detached at abc)\x1f*\nrefs/heads/feature/HEAD\x1f \nrefs/remotes/origin/HEAD\x1f \n').map((b) => b.name), ['feature/HEAD']);
});

test('JSON error offset matches V8 positions when the engine gives none (WebKit)', async () => {
  const { jsonErrorOffset } = await import('../src/core/convert.mjs');
  for (const t of ['{"a":1,}', '[1,2', '{"a" 1}', '{"a":"x\\q"}', '[1] 2', '{"a":01}']) {
    let v8 = null; try { JSON.parse(t); } catch (e) { v8 = Number(/position (\d+)/.exec(e.message)?.[1]); }
    assert.equal(jsonErrorOffset(t), v8, t);
  }
  assert.equal(jsonErrorOffset('{"a":1}'), 7);
  assert.equal(jsonErrorOffset('{"a":[true,nul]}'), 11);
});
