// Spell check: word extraction (unit) and the main-process service with the real English dictionary.
import test from 'node:test';
import assert from 'node:assert/strict';
import { extractWords, isProse, isProseToken } from '../src/core/spellWords.mjs';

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

