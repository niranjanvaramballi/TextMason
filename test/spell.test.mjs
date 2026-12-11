// Spell check: word extraction (unit) and the main-process service with the real English dictionary.
import test from 'node:test';
import assert from 'node:assert/strict';
import { extractWords, isProse, isProseToken } from '../src/core/spellWords.mjs';
import { createSpellService } from '../src/main/spell.mjs';

test('extractWords splits identifiers and skips codes, caps, digits and URLs', () => {
  const w = extractWords("The quikc fox isn't parseHTTPRequest snake_case see https://x.com/abc a@b.com ID 42abc Éclair go");
  assert.deepEqual(w.map((x) => x.word), ['The', 'quikc', 'fox', "isn't", 'parse', 'Request', 'snake', 'case', 'see', 'Éclair']);
  assert.equal(w[1].offset, 4);
  assert.deepEqual(extractWords("'quoted'").map((x) => x.word), ['quoted']);
  assert.deepEqual(extractWords('ab cd', { minLength: 2 }).map((x) => x.word), ['ab', 'cd']);
});

test('prose languages and prose tokens', () => {
  assert.ok(isProse('markdown')); assert.ok(isProse('PlainText')); assert.equal(isProse('java'), false);
  assert.ok(isProseToken('comment.java')); assert.ok(isProseToken('string.js'));
  assert.equal(isProseToken('string.escape.js'), false); assert.equal(isProseToken('keyword.java'), false); assert.equal(isProseToken('regexp.js'), false);
});

test('spell service: check, suggest, personal dictionary', async () => {
  let saved = { words: ['textmason'] };
  const store = { get: async () => saved, set: async (v) => { saved = v; } };
  const s = createSpellService({ store });
  assert.deepEqual(await s.check(['quick', 'quikc', 'textmason', 'quikc', '', 5]), ['quikc']);
  assert.ok((await s.suggest('quikc')).includes('quick'));
  assert.deepEqual(await s.suggest(''), []);
  assert.equal(await s.add('Zorblax'), true); assert.deepEqual(saved.words, ['Zorblax', 'textmason']);
  assert.deepEqual(await s.check(['Zorblax']), []);
  assert.equal(await s.add(''), false);
  await assert.rejects(s.check('word'), /list of words/);
});

test('spell service loads the dictionary once, even with concurrent calls', async () => {
  let loads = 0;
  const s = createSpellService({ store: { get: async () => ({}), set: async () => {} }, loadDictionary: async () => { loads++; return (await import('dictionary-en')).default; } });
  await Promise.all([s.check(['a']), s.check(['b']), s.suggest('cta')]);
  assert.equal(loads, 1);
});
