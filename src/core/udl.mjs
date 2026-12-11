// User Defined Languages (FR-L03): compile a simple JSON definition into
// a Monarch tokenizer, a language configuration and a folding scanner.
//
// Definition format (all fields optional except id/name):
// {
//   "id": "mylang", "name": "My Language", "extensions": [".my"], "firstLine": "^#!.*mylang",
//   "caseInsensitive": true,
//   "keywords": { "keyword": [...], "type": [...], "builtin": [...], "constant": [...] },
//   "operators": ["+","-","=="], "lineComment": "//", "blockComment": ["/*","*/"],
//   "strings": ["\"", "'"], "escape": "\\",
//   "numbers": { "hexPrefix": "0x", "binPrefix": "0b", "suffixes": ["L","f"] },
//   "folding": [["begin","end"], ["{","}"]], "brackets": [["(",")"],["[","]"]]
// }

const esc = (s) => s.replace(/[.*+?^${}()|[\]\\/]/g, '\\$&');

export function validateUdl(def) {
  const errors = [];
  if (!def || typeof def !== 'object') return ['Definition must be an object'];
  if (!/^[a-z][\w-]*$/i.test(def.id || '')) errors.push('id must be an identifier');
  if (!def.name) errors.push('name is required');
  if (def.blockComment && (!Array.isArray(def.blockComment) || def.blockComment.length !== 2)) errors.push('blockComment must be [open, close]');
  for (const f of def.folding || []) if (!Array.isArray(f) || f.length !== 2) errors.push('folding entries must be [open, close]');
  return errors;
}

export function compileMonarch(def) {
  const groups = def.keywords || {};
  const tokenFor = { keyword: 'keyword', type: 'type', builtin: 'predefined', constant: 'constant' };
  const root = [];
  if (def.lineComment) root.push([new RegExp(esc(def.lineComment) + '.*$'), 'comment']);
  if (def.blockComment) root.push([new RegExp(esc(def.blockComment[0])), 'comment', '@blockComment']);
  for (const q of def.strings || ['"', "'"]) root.push([new RegExp(esc(q)), 'string', `@str_${q.charCodeAt(0)}`]);
  const n = def.numbers || {};
  const suf = (n.suffixes || []).map(esc).join('|');
  const sufRe = suf ? `(?:${suf})?` : '';
  if (n.hexPrefix) root.push([new RegExp(esc(n.hexPrefix) + '[0-9a-fA-F_]+' + sufRe), 'number.hex']);
  if (n.binPrefix) root.push([new RegExp(esc(n.binPrefix) + '[01_]+' + sufRe), 'number.binary']);
  if (n.hexSuffix) root.push([new RegExp('[0-9][0-9a-fA-F]*' + esc(n.hexSuffix)), 'number.hex']);
  root.push([new RegExp('\\d+(?:\\.\\d+)?(?:[eE][+-]?\\d+)?' + sufRe), 'number']);
  const cases = {};
  for (const [g, words] of Object.entries(groups)) if (Array.isArray(words) && words.length) cases[`@${g}`] = tokenFor[g] || 'keyword';
  cases['@default'] = 'identifier';
  root.push([/[A-Za-z_$][\w$]*/, { cases }]);
  if ((def.operators || []).length) root.push([new RegExp((def.operators || []).slice().sort((a, b) => b.length - a.length).map(esc).join('|')), 'operator']);
  root.push([/[{}()[\]]/, '@brackets']);
  root.push([/\s+/, 'white']);

  const tokenizer = { root };
  if (def.blockComment) tokenizer.blockComment = [[new RegExp('[^' + esc(def.blockComment[1][0]) + ']+'), 'comment'], [new RegExp(esc(def.blockComment[1])), 'comment', '@pop'], [/./, 'comment']];
  const e = def.escape === undefined ? '\\' : def.escape;
  for (const q of def.strings || ['"', "'"]) {
    const st = [];
    if (e) st.push([new RegExp(esc(e) + '.'), 'string.escape']);
    st.push([new RegExp(`[^${esc(q)}${e ? esc(e) : ''}]+`), 'string']);
    st.push([new RegExp(esc(q)), 'string', '@pop']);
    tokenizer[`str_${q.charCodeAt(0)}`] = st;
  }
  const lang = { defaultToken: '', ignoreCase: !!def.caseInsensitive, tokenizer };
  for (const [g, words] of Object.entries(groups)) if (Array.isArray(words)) lang[g] = def.caseInsensitive ? words.map((w) => w.toLowerCase()) : words;
  return lang;
}

export function compileLanguageConfiguration(def) {
  const brackets = def.brackets || [['{', '}'], ['[', ']'], ['(', ')']];
  const quotes = (def.strings || ['"', "'"]).map((q) => ({ open: q, close: q }));
  return {
    comments: { lineComment: def.lineComment || undefined, blockComment: def.blockComment || undefined },
    brackets,
    autoClosingPairs: [...brackets.map(([open, close]) => ({ open, close })), ...quotes],
    surroundingPairs: [...brackets.map(([open, close]) => ({ open, close })), ...quotes],
  };
}

/** Keyword-based folding: returns [{start, end}] (1-based lines). */
export function foldingRanges(text, def) {
  const pairs = def.folding || []; if (!pairs.length) return [];
  const lines = text.split(/\r\n|\r|\n/); const out = []; const stack = [];
  const ci = !!def.caseInsensitive;
  const tokRe = (w) => (/^\w+$/.test(w) ? new RegExp(`\\b${esc(w)}\\b`, ci ? 'gi' : 'g') : new RegExp(esc(w), 'g'));
  const matchers = pairs.map(([o, c], i) => ({ i, o: tokRe(o), c: tokRe(c) }));
  const lc = def.lineComment;
  lines.forEach((raw, li) => {
    const line = lc && raw.includes(lc) ? raw.slice(0, raw.indexOf(lc)) : raw;
    const events = [];
    for (const m of matchers) {
      for (const x of line.matchAll(m.o)) events.push({ pos: x.index, type: 'o', i: m.i });
      for (const x of line.matchAll(m.c)) events.push({ pos: x.index, type: 'c', i: m.i });
    }
    events.sort((a, b) => a.pos - b.pos);
    for (const ev of events) {
      if (ev.type === 'o') stack.push({ i: ev.i, line: li + 1 });
      else { for (let k = stack.length - 1; k >= 0; k--) if (stack[k].i === ev.i) { const s = stack.splice(k, 1)[0]; if (li + 1 > s.line) out.push({ start: s.line, end: li + 1 }); break; } }
    }
  });
  return out.sort((a, b) => a.start - b.start);
}

export const SAMPLE_UDL = {
  id: 'textmasonini', name: 'TextMason Sample (INI-like)', extensions: ['.kini'],
  caseInsensitive: true, lineComment: ';', strings: ['"'],
  keywords: { keyword: ['section', 'end', 'include'], constant: ['true', 'false', 'on', 'off'] },
  operators: ['='], numbers: { hexPrefix: '0x', suffixes: ['k', 'm'] }, folding: [['section', 'end']],
};
