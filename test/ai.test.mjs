// AI assistant: Markdown subset parsing (rendered with textContent only) and transcript-to-API conversion.
import test from 'node:test';
import assert from 'node:assert/strict';
import { parseBlocks, parseInline, toApiMessages, contextLabel } from '../src/core/aiText.mjs';

test('fenced code blocks keep their text verbatim, including HTML', () => {
  const b = parseBlocks('Intro\n\n```js\nconst a = "<img src=x onerror=alert(1)>";\n```\nAfter');
  assert.deepEqual(b[0], { type: 'para', inlines: [{ type: 'text', text: 'Intro' }] });
  assert.deepEqual(b[1], { type: 'code', lang: 'js', code: 'const a = "<img src=x onerror=alert(1)>";', closed: true });
  assert.deepEqual(b[2].inlines, [{ type: 'text', text: 'After' }]);
  const t = parseBlocks('~~~~\n```\ninner\n```\n~~~~');
  assert.equal(t.length, 1); assert.equal(t[0].code, '```\ninner\n```'); assert.equal(t[0].lang, '');
});

test('an unclosed fence while streaming runs to the end', () => {
  const b = parseBlocks('Here:\r\n```python\nprint(1)\n');
  assert.deepEqual(b[1], { type: 'code', lang: 'python', code: 'print(1)\n', closed: false });
});

test('headings, lists and paragraphs', () => {
  const b = parseBlocks('# Title ##\nline one\nline two\n\n- a\n* b\n\n1. x\n2) y\n- z\ntext');
  assert.deepEqual(b.map((x) => x.type), ['heading', 'para', 'list', 'list', 'list', 'para']);
  assert.equal(b[0].level, 1); assert.deepEqual(b[0].inlines, [{ type: 'text', text: 'Title' }]);
  assert.equal(b[1].inlines[0].text, 'line one\nline two');
  assert.equal(b[2].ordered, false); assert.equal(b[2].items.length, 2);
  assert.equal(b[3].ordered, true); assert.deepEqual(b[3].items.map((i) => i[0].text), ['x', 'y']);
  assert.equal(b[4].ordered, false);
  assert.ok(b.every((x) => !('open' in x)));
  assert.deepEqual(parseBlocks(''), []);
  assert.deepEqual(parseBlocks(null), []);
  const sep = parseBlocks('- a\n\n- b');
  assert.equal(sep.length, 2, 'a blank line ends a list');
});

test('inline code, bold and italic; other markup stays literal', () => {
  assert.deepEqual(parseInline('use `a<b>` and **strong** or *em* [link](javascript:x) 2*3*4'), [
    { type: 'text', text: 'use ' }, { type: 'code', text: 'a<b>' }, { type: 'text', text: ' and ' }, { type: 'bold', text: 'strong' },
    { type: 'text', text: ' or ' }, { type: 'italic', text: 'em' }, { type: 'text', text: ' [link](javascript:x) 2*3*4' },
  ]);
  assert.deepEqual(parseInline('`` a`b ``'), [{ type: 'code', text: 'a`b' }]);
  assert.deepEqual(parseInline(''), []);
});

test('toApiMessages skips failed turns, joins same-role turns and starts with the user', () => {
  assert.deepEqual(toApiMessages([
    { role: 'assistant', text: 'Welcome' },
    { role: 'user', text: 'q1' }, { role: 'assistant', text: '', error: 'Overloaded' },
    { role: 'user', text: 'q2' }, { role: 'assistant', text: 'a2' }, { role: 'assistant', text: 'partial', pending: true },
    { role: 'system', text: 'x' }, { role: 'user', text: '  ' }, { role: 'user', text: 'q3' },
  ]), [{ role: 'user', content: 'q1\n\nq2' }, { role: 'assistant', content: 'a2' }, { role: 'user', content: 'q3' }]);
  assert.deepEqual(toApiMessages([]), []);
});

test('contextLabel describes what was sent', () => {
  assert.equal(contextLabel(null), '');
  assert.equal(contextLabel({ fileName: 'a.rs', language: 'rust', selection: 'x\ny\r\nz' }), 'a.rs · rust · 3 lines selected');
  assert.equal(contextLabel({ selection: 'abc' }), '3 characters selected');
  assert.equal(contextLabel({}), '');
});
