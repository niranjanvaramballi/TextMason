// Unit tests for the Token Minimizer sample's engine (docs/examples/extensions/token-minimizer/core.js):
// for each language fixture, comments go, strings and look-alikes stay byte-for-byte, a second run changes
// nothing, and the language is recognised from the file name and from the content.
import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const require = createRequire(import.meta.url);
const TM = require(path.join(ROOT, 'docs', 'examples', 'extensions', 'token-minimizer', 'core.js'));
const FIXTURES = require(path.join(ROOT, 'test', 'fixtures', 'token-minimizer', 'fixtures.cjs'));

test('token minimizer: 32 language families, each with a fixture', () => {
  const specs = Object.keys(TM.SPECS);
  assert.equal(specs.length, 32);
  const covered = new Set(FIXTURES.map((f) => f.lang));
  assert.deepEqual(specs.filter((k) => k !== 'text' && !covered.has(k)), []);
});

for (const f of FIXTURES) {
  test(`token minimizer: ${f.id}`, () => {
    assert.equal(TM.byFileName(f.file) || TM.detect(f.src), f.lang, 'language from file name');
    if (f.detect) assert.equal(TM.detect(f.src), f.detect, 'language from content');
    for (const preset of ['code', 'max']) {
      const r = TM.minimize(f.src, TM.PRESETS[preset], f.lang);
      for (const d of f.drop.concat(preset === 'max' ? f.dropMax || [] : [])) assert.ok(!r.out.includes(d), `${preset}: should drop ${JSON.stringify(d)}\n${r.out}`);
      for (const k of f.keep) assert.ok(r.out.includes(k), `${preset}: should keep ${JSON.stringify(k)}\n${r.out}`);
      assert.equal(TM.minimize(r.out, TM.PRESETS[preset], f.lang).out, r.out, `${preset}: idempotent`);
      assert.ok(r.after < r.before, `${preset}: saves tokens`);
    }
  });
}

test('token minimizer: logs preset', () => {
  const log = '2026-12-17T22:14:03.118Z INFO request id=3f2b9c1e-8a4d-4b7e-9c11-2d5e6f708a91\n2026-12-17T22:14:03.120Z DEBUG attempt 1\n2026-12-17T22:14:03.221Z DEBUG attempt 2\n'
    + '    at handler (/srv/app/src/a.js:1:1)\n    at next (/srv/app/node_modules/express/lib/router/route.js:149:13)\n    at Route.dispatch (/srv/app/node_modules/express/lib/router/route.js:119:3)\n'
    + '\x1b[31mred\x1b[0m commit=9f86d081884c7d659a2feaa0c55ad015a3bf4f1b';
  const out = TM.minimize(log, TM.PRESETS.logs, 'text').out;
  assert.ok(!out.includes('2026-12-17T'));
  assert.ok(out.includes('id=3f2b9c1e\n'));
  assert.ok(out.includes('attempt 1 (×2, numbers vary)'));
  assert.ok(out.includes('/srv/app/src/a.js') && out.includes('... 2 library frames'));
  assert.ok(!out.includes('\x1b') && out.includes('commit=9f86d08') && !out.includes('9f86d081884'));
});

test('token minimizer: prompt preset leaves code alone', () => {
  const p = 'Hi Claude! Could you please refactor this? Keep `just` as is.\n\n```js\n// please keep me\nconst really = 1;\n```\nThank you so much!';
  const out = TM.minimize(p, TM.PRESETS.prompt, 'text').out;
  assert.ok(out.startsWith('Refactor this?'));
  assert.ok(out.includes('`just`') && out.includes('// please keep me\nconst really = 1;'));
  assert.ok(!/Thank you|Hi Claude/.test(out));
  assert.equal(TM.minimize('“hi” — it’s…', TM.PRESETS.prompt, 'text').out, '"hi" - it\'s...');
});

test('token minimizer: json preset and base64', () => {
  const j = JSON.stringify({ a: 1, b: null, c: [], d: { e: '' }, f: [1, { g: null }] }, null, 2);
  assert.equal(TM.minimize(j, TM.PRESETS.json, 'auto').out, '{"a":1,"f":[1,{}]}');
  assert.ok(TM.minimize('{"a":1,', TM.PRESETS.json, 'auto').out.startsWith('{"a":1,'));
  assert.equal(TM.minimize(`x = "data:image/png;base64,${'A'.repeat(4000)}"`, TM.PRESETS.json, 'text').out, 'x = "data:image/png;base64,[3KB]"');
});

test('token minimizer: indentation is changed only where it is safe', () => {
  const py = 'def f():\n    s = """\n        keep this indent\n    """\n    return s\n';
  const out = TM.minimize(py, { ind: 'one' }, 'py').out;
  assert.ok(out.includes('        keep this indent\n    """'), 'multi-line string untouched');
  assert.ok(out.includes('\n return s'));
  const hs = 'main = do\n  let a = 1\n      b = 2\n  print (a + b)\n';
  assert.equal(TM.minimize(hs, { ind: 'one' }, 'hs').out, hs, 'Haskell layout kept');
  assert.equal(TM.minimize('all:\n\techo hi\n', { ind: 'none' }, 'make').out, 'all:\n\techo hi\n', 'Makefile tabs kept');
  assert.equal(TM.minimize('x = "a    b";   y = 1;', { spaces: 1 }, 'c').out, 'x = "a    b"; y = 1;');
  assert.equal(TM.minimize('s = "“quoted”" // “c”', { uni: 1 }, 'c').out, 's = "“quoted”" // "c"');
});

test('token minimizer: editor helpers', () => {
  assert.equal(TM.langForEditor('typescriptreact'), 'c');
  assert.equal(TM.langForEditor('unknown-id', '/ws/a.py'), 'py');
  assert.equal(TM.langForEditor('', ''), 'auto');
  assert.equal(TM.summary({ before: 12345, after: 6000 }), '12.3k → 6,000 tokens (−51%)');
  assert.equal(TM.summary({ before: 0, after: 0 }), '0 → 0 tokens (−0%)');
  assert.equal(TM.presetOptions('nope').com, 1, 'unknown preset falls back to code');
  assert.equal(TM.presetOptions('code', false).keepDir, false);
  assert.equal(TM.est(''), 0);
  assert.ok(TM.est('hello world') < TM.est('hello world, how are you today?'));
});

test('token minimizer: 1 MB of code in a few seconds', () => {
  const f = FIXTURES.find((x) => x.id === 'javascript');
  const big = f.src.repeat(Math.ceil(1e6 / f.src.length));
  const t0 = Date.now(); TM.minimize(big, TM.PRESETS.max, 'c');
  assert.ok(Date.now() - t0 < 10000);
});
