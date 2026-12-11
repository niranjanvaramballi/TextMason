// Pure, DOM-free text transformation functions (FR-T01..T08, FR-ED06).
// Every function takes a string (or lines) and returns a string.

export const splitLines = (text) => text.split(/\r\n|\r|\n/);
const eolOf = (text) => (text.includes('\r\n') ? '\r\n' : text.includes('\r') && !text.includes('\n') ? '\r' : '\n');
const mapLines = (text, fn) => { const eol = eolOf(text); return splitLines(text).map(fn).join(eol); };
const withLines = (text, fn) => { const eol = eolOf(text); return fn(splitLines(text)).join(eol); };

// ---- Case (FR-T01)
export const upper = (t) => t.toUpperCase();
export const lower = (t) => t.toLowerCase();
export const titleCase = (t) => t.toLowerCase().replace(/(^|[^\p{L}\p{N}'’])(\p{L})/gu, (m, a, b) => a + b.toUpperCase());
export const sentenceCase = (t) => t.toLowerCase().replace(/(^\s*|[.!?]\s+)(\p{L})/gu, (m, a, b) => a + b.toUpperCase());
export const invertCase = (t) => [...t].map((c) => (c === c.toUpperCase() ? c.toLowerCase() : c.toUpperCase())).join('');

// ---- Sort (FR-T02)
/**
 * @param {string} text
 * @param {{descending?:boolean, caseSensitive?:boolean, numeric?:boolean, unique?:boolean,
 *          keys?: Array<{type:'column', start:number, end?:number} | {type:'field', delimiter:string, index:number}>}} opts
 *   column start/end are 1-based inclusive; field index is 1-based. Up to 3 keys.
 */
export function sortLines(text, opts = {}) {
  const { descending = false, caseSensitive = false, numeric = false, unique = false } = opts;
  const keys = (opts.keys && opts.keys.length ? opts.keys : [{ type: 'whole' }]).slice(0, 3);
  const extract = (line, k) => {
    let v = line;
    if (k.type === 'column') v = line.substring(k.start - 1, k.end ? k.end : undefined);
    else if (k.type === 'field') v = line.split(k.delimiter ?? ',')[k.index - 1] ?? '';
    return caseSensitive ? v : v.toLowerCase();
  };
  const collator = new Intl.Collator(undefined, { sensitivity: caseSensitive ? 'variant' : 'base', numeric: false });
  const cmpVal = (a, b) => {
    if (numeric) {
      const na = parseFloat(a), nb = parseFloat(b);
      const aN = Number.isNaN(na), bN = Number.isNaN(nb);
      if (aN && bN) return collator.compare(a, b);
      if (aN) return 1; if (bN) return -1;
      return na - nb;
    }
    return a < b ? -1 : a > b ? 1 : 0;
  };
  return withLines(text, (lines) => {
    const decorated = lines.map((l, i) => ({ l, i, k: keys.map((k) => extract(l, k)) }));
    decorated.sort((x, y) => {
      for (let j = 0; j < keys.length; j++) { const c = cmpVal(x.k[j], y.k[j]); if (c) return descending ? -c : c; }
      return x.i - y.i; // stable
    });
    let out = decorated.map((d) => d.l);
    if (unique) { const seen = new Set(); out = out.filter((l) => { const k = caseSensitive ? l : l.toLowerCase(); if (seen.has(k)) return false; seen.add(k); return true; }); }
    return out;
  });
}

// ---- Line clean-up (FR-T03)
export const removeDuplicateLines = (t, { consecutiveOnly = false, caseSensitive = true } = {}) => withLines(t, (lines) => {
  const norm = (l) => (caseSensitive ? l : l.toLowerCase());
  if (consecutiveOnly) return lines.filter((l, i) => i === 0 || norm(l) !== norm(lines[i - 1]));
  const seen = new Set(); return lines.filter((l) => (seen.has(norm(l)) ? false : (seen.add(norm(l)), true)));
});
export const deleteBlankLines = (t, { whitespaceOnly = true } = {}) => withLines(t, (ls) => ls.filter((l) => (whitespaceOnly ? l.trim() !== '' : l !== '')));
export const trimTrailing = (t) => mapLines(t, (l) => l.replace(/[ \t]+$/, ''));
export const trimLeading = (t) => mapLines(t, (l) => l.replace(/^[ \t]+/, ''));
export const trimBoth = (t) => mapLines(t, (l) => l.trim());
export const reverseLines = (t) => withLines(t, (ls) => ls.reverse());
export function shuffleLines(t, rand = Math.random) {
  return withLines(t, (ls) => { for (let i = ls.length - 1; i > 0; i--) { const j = Math.floor(rand() * (i + 1)); [ls[i], ls[j]] = [ls[j], ls[i]]; } return ls; });
}
export const joinLines = (t, sep = '') => splitLines(t).map((l, i) => (i === 0 ? l.replace(/\s+$/, '') : l.trim())).join(sep);
export const joinLinesWithSpaces = (t) => joinLines(t, ' ');
export function splitLinesAt(t, width) {
  return mapLines(t, (l) => {
    if (l.length <= width) return l;
    const out = []; let cur = '';
    for (const w of l.split(/(\s+)/)) {
      if ((cur + w).length > width && cur.trim()) { out.push(cur.replace(/\s+$/, '')); cur = w.trimStart(); } else cur += w;
    }
    if (cur) out.push(cur);
    return out.join('\n');
  });
}

// ---- Whitespace (FR-T04)
export const tabsToSpaces = (t, size = 4) => mapLines(t, (l) => {
  let out = ''; for (const c of l) { if (c === '\t') { const n = size - (out.length % size); out += ' '.repeat(n); } else out += c; } return out;
});
export const spacesToTabs = (t, size = 4, { leadingOnly = true } = {}) => mapLines(t, (l) => {
  if (leadingOnly) {
    const m = l.match(/^[ \t]*/)[0]; const rest = l.slice(m.length);
    const width = tabsToSpaces(m, size).length;
    return '\t'.repeat(Math.floor(width / size)) + ' '.repeat(width % size) + rest;
  }
  const expanded = tabsToSpaces(l, size); let out = '';
  for (let i = 0; i < expanded.length; i += size) {
    const chunk = expanded.slice(i, i + size);
    out += chunk.length === size && / {2,}$/.test(chunk) ? chunk.replace(/ +$/, '') + '\t' : chunk;
  }
  return out;
});

// ---- Encode/decode (FR-T05)
const utf8ToBin = (s) => { const b = new TextEncoder().encode(s); let r = ''; for (const x of b) r += String.fromCharCode(x); return r; };
const binToUtf8 = (s) => new TextDecoder().decode(Uint8Array.from(s, (c) => c.charCodeAt(0)));
export const base64Encode = (t) => btoa(utf8ToBin(t));
export const base64Decode = (t) => binToUtf8(atob(t.replace(/\s+/g, '')));
export const urlEncodeFull = (t) => encodeURIComponent(t);
export const urlEncodeSelective = (t) => encodeURI(t);
export const urlDecode = (t) => decodeURIComponent(t.replace(/\+/g, ' '));
const ENT = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };
export const htmlEncode = (t) => t.replace(/[&<>"']/g, (c) => ENT[c]);
const NAMED = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', copy: '©', reg: '®', euro: '€', hellip: '…', mdash: '—', ndash: '–' };
export const htmlDecode = (t) => t.replace(/&(#x[0-9a-f]+|#\d+|[a-z]+);/gi, (m, e) => {
  if (e[0] === '#') return String.fromCodePoint(e[1].toLowerCase() === 'x' ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10));
  return NAMED[e.toLowerCase()] ?? m;
});
export const jsonEscape = (t) => JSON.stringify(t).slice(1, -1);
export const jsonUnescape = (t) => JSON.parse('"' + t.replace(/(^|[^\\])"/g, '$1\\"') + '"');

// ---- Formatting (FR-T06)
export const jsonPretty = (t, indent = 2) => JSON.stringify(JSON.parse(t), null, indent);
export const jsonMinify = (t) => JSON.stringify(JSON.parse(t));
export function xmlPretty(xml, indent = '  ') {
  const tokens = xml.replace(/>\s+</g, '><').trim().split(/(<[^>]+>)/).filter((s) => s.trim() !== '');
  let depth = 0; const out = [];
  for (let i = 0; i < tokens.length; i++) {
    const tok = tokens[i];
    if (/^<\//.test(tok)) { depth = Math.max(0, depth - 1); out.push(indent.repeat(depth) + tok); }
    else if (/^<[^!?][^>]*[^/]>$/.test(tok) || /^<[a-zA-Z]>$/.test(tok)) {
      // inline text element: <a>text</a>
      if (tokens[i + 1] && !tokens[i + 1].startsWith('<') && tokens[i + 2] && /^<\//.test(tokens[i + 2])) {
        out.push(indent.repeat(depth) + tok + tokens[i + 1] + tokens[i + 2]); i += 2;
      } else { out.push(indent.repeat(depth) + tok); depth++; }
    } else out.push(indent.repeat(depth) + tok.trim());
  }
  return out.join('\n');
}

// ---- Align (FR-T07)
export function alignOn(t, token = '=') {
  return withLines(t, (ls) => {
    const col = Math.max(...ls.map((l) => { const i = l.indexOf(token); return i < 0 ? -1 : l.slice(0, i).replace(/\s+$/, '').length; }));
    if (col < 0) return ls;
    return ls.map((l) => { const i = l.indexOf(token); if (i < 0) return l; const left = l.slice(0, i).replace(/\s+$/, ''); return left.padEnd(col) + ' ' + token + ' ' + l.slice(i + token.length).replace(/^\s+/, ''); });
  });
}

// ---- Column editor (FR-ED04)
/** Returns an array of strings to insert, one per line. */
export function columnSequence(count, { start = 1, step = 1, pad = 0, padChar = '0', radix = 10, uppercase = true, prefix = '', text = null } = {}) {
  const out = [];
  for (let i = 0; i < count; i++) {
    if (text !== null) { out.push(text); continue; }
    let s = Math.abs(start + i * step).toString(radix); if (uppercase) s = s.toUpperCase();
    s = s.padStart(pad, padChar); if (start + i * step < 0) s = '-' + s;
    out.push(prefix + s);
  }
  return out;
}

// ---- Line operations on full text by line numbers (1-based, inclusive)
export function selectLinesMatching(text, regex) {
  const re = regex instanceof RegExp ? regex : new RegExp(regex);
  return splitLines(text).map((l, i) => (re.test(l) ? i + 1 : 0)).filter(Boolean);
}
export function removeLines(text, lineNumbers, { invert = false } = {}) {
  const set = new Set(lineNumbers);
  return withLines(text, (ls) => ls.filter((_, i) => (invert ? set.has(i + 1) : !set.has(i + 1))));
}
export const pickLines = (text, lineNumbers) => { const set = new Set(lineNumbers); return splitLines(text).filter((_, i) => set.has(i + 1)).join(eolOf(text)); };

// ---- EOL helpers (FR-E03)
export const detectEol = (t) => { const crlf = (t.match(/\r\n/g) || []).length; const lf = (t.match(/(?<!\r)\n/g) || []).length; const cr = (t.match(/\r(?!\n)/g) || []).length; if (!crlf && !lf && !cr) return null; return crlf >= lf && crlf >= cr ? 'CRLF' : lf >= cr ? 'LF' : 'CR'; };
export const convertEol = (t, eol) => t.replace(/\r\n|\r|\n/g, { CRLF: '\r\n', LF: '\n', CR: '\r' }[eol]);

// ---- Case-changing replace (FR-S01): apply \U \L \E \u \l to a replacement result
export function applyCaseEscapes(s) {
  if (!/\\[ULEul]/.test(s)) return s;
  let out = '', mode = null, once = null;
  for (let i = 0; i < s.length; i++) {
    if (s[i] === '\\' && 'ULEul'.includes(s[i + 1])) { const c = s[++i]; if (c === 'U' || c === 'L') mode = c; else if (c === 'E') mode = null; else once = c; continue; }
    let ch = s[i];
    if (mode === 'U') ch = ch.toUpperCase(); else if (mode === 'L') ch = ch.toLowerCase();
    if (once) { ch = once === 'u' ? ch.toUpperCase() : ch.toLowerCase(); once = null; }
    out += ch;
  }
  return out;
}
/** Extended-mode escapes for non-regex search (\n \r \t \0 \xHH \uHHHH \\). */
export const unescapeExtended = (s) => s.replace(/\\(x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|[nrt0\\])/g, (m, e) => ({ n: '\n', r: '\r', t: '\t', 0: '\0', '\\': '\\' }[e] ?? String.fromCharCode(parseInt(e.slice(1), 16))));

/**
 * Expand a replacement template for one regex match (BUG-004: uses the real match, so lookbehind,
 * anchors and word boundaries work). Supports $& $1..$99 $<name> $$ and \1..\9, \n \t \r, \U \L \E \u \l.
 * @param {string} template @param {RegExpExecArray|string[]} m match array (m[0] full match, m.groups optional)
 */
export function expandReplacement(template, m, { regex = true, extended = false } = {}) {
  if (!regex) return extended ? unescapeExtended(template) : template;
  // CR-B01: tokenise the template first, so case escapes apply to the output but text captured from the
  // document is inserted verbatim (a captured "C:\Users" must not be read as \U).
  const parts = []; // {lit} | {case}
  const lit = (t) => { if (parts.length && 'lit' in parts[parts.length - 1]) parts[parts.length - 1].lit += t; else parts.push({ lit: t }); };
  for (let i = 0; i < template.length; i++) {
    const c = template[i], d = template[i + 1];
    if (c === '$') {
      if (d === '$') { lit('$'); i++; continue; }
      if (d === '&') { lit(m[0]); i++; continue; }
      if (d === '<') { const end = template.indexOf('>', i); if (end > 0) { lit(m.groups?.[template.slice(i + 2, end)] ?? ''); i = end; continue; } }
      if (/\d/.test(d || '')) { let n = d; if (/\d/.test(template[i + 2] || '') && +(d + template[i + 2]) < m.length) n += template[i + 2]; if (+n < m.length) { lit(m[+n] ?? ''); i += n.length; continue; } }
      lit(c); continue;
    }
    if (c === '\\') {
      if (/[1-9]/.test(d || '') && +d < m.length) { lit(m[+d] ?? ''); i++; continue; }
      if (d === 'n') { lit('\n'); i++; continue; } if (d === 't') { lit('\t'); i++; continue; } if (d === 'r') { lit('\r'); i++; continue; }
      if (d === '\\') { lit('\\'); i++; continue; }
      if ('ULEul'.includes(d || '')) { parts.push({ case: d }); i++; continue; }
    }
    lit(c);
  }
  let out = '', mode = null, once = null;
  for (const p of parts) {
    if (p.case) { if (p.case === 'U' || p.case === 'L') mode = p.case; else if (p.case === 'E') mode = null; else once = p.case; continue; }
    let t = mode === 'U' ? p.lit.toUpperCase() : mode === 'L' ? p.lit.toLowerCase() : p.lit;
    if (once && t) { t = (once === 'u' ? t[0].toUpperCase() : t[0].toLowerCase()) + t.slice(1); once = null; }
    out += t;
  }
  return out;
}
/** Replace every match of `re` (global) in `text` using expandReplacement. Returns {text, count}. */
export function replaceAllText(text, re, template, opts) {
  let count = 0;
  const out = text.replace(re, (...args) => {
    count++;
    const hasGroups = typeof args[args.length - 1] === 'object';
    const m = args.slice(0, hasGroups ? -3 : -2); if (hasGroups) m.groups = args[args.length - 1];
    return expandReplacement(template, m, opts);
  });
  return { text: out, count };
}

// ---- transpose (FR-TP-019)
const graphemes = (s) => [...new Intl.Segmenter(undefined, { granularity: 'grapheme' }).segment(s)].map((x) => x.segment);
/** Swap the characters (grapheme clusters) around the cursor; at line end, the last two. col is a 1-based UTF-16 column. */
export function transposeChars(line, col) {
  const g = graphemes(line); if (g.length < 2 || col < 2) return null;
  let i = graphemes(line.slice(0, col - 1)).length; // clusters before the cursor
  if (i >= g.length) i = g.length - 1;
  [g[i - 1], g[i]] = [g[i], g[i - 1]];
  return { line: g.join(''), col: g.slice(0, i + 1).join('').length + 1 };
}
/** Swap the word at (or before) the cursor with the next word; at the last word, with the previous one. */
export function transposeWords(line, col) {
  const words = [...line.matchAll(/[\p{L}\p{N}_]+/gu)].map((m) => ({ s: m.index, e: m.index + m[0].length }));
  if (words.length < 2) return null;
  const c = col - 1; let k = 0;
  for (let n = 0; n < words.length; n++) if (words[n].s <= c) k = n;
  const [a, b] = k >= words.length - 1 ? [words[k - 1], words[k]] : [words[k], words[k + 1]];
  const out = line.slice(0, a.s) + line.slice(b.s, b.e) + line.slice(a.e, b.s) + line.slice(a.s, a.e) + line.slice(b.e);
  return { line: out, col: b.e + 1 };
}

// ---- paragraphs (FR-TP-018)
// A paragraph is split into blocks: a block keeps one line prefix (indent plus a comment marker // # -- ; > or "* "),
// a list item ("- ", "* ", "+ ", "1. ", "1) ") starts a new block with a hanging indent, and comment openers/closers,
// prefix-only lines and lines with a different prefix are left exactly as they are.
const PREFIX = /^[ \t]*(?:(?:\/\/+|#+|--|;+|>+|\*(?=[ \t]|$))[ \t]?)?/;
const LIST = /^(?:[-*+]|\d+[.)])[ \t]+/;
const VERBATIM = /^[ \t]*(?:\/\*|\*\/)/;
const width = (s, tab) => { let w = 0; for (const ch of s) w = ch === '\t' ? w + tab - (w % tab) : w + 1; return w; };
function blocks(lines) {
  const out = []; let cur = null;
  for (const line of lines) {
    const pre = PREFIX.exec(line)[0]; const body = line.slice(pre.length);
    if (VERBATIM.test(line) || !body.trim()) { out.push({ verbatim: line }); cur = null; continue; }
    const lm = LIST.exec(body);
    if (cur && !lm && (pre === cur.prefix || pre === cur.hang)) { cur.words.push(...body.split(/\s+/).filter(Boolean)); continue; }
    const marker = lm ? lm[0] : '';
    cur = { prefix: pre, first: pre + marker, hang: pre + ' '.repeat(marker.length), words: body.slice(marker.length).split(/\s+/).filter(Boolean) };
    out.push(cur);
  }
  return out;
}
const paragraphs = (t) => t.split(/(\r?\n[ \t]*\r?\n(?:[ \t]*\r?\n)*)/); // keeps the blank-line separators
const paraEol = (t) => (/\r\n/.test(t) ? '\r\n' : '\n');
/** Re-wrap each paragraph to `max` columns (tabs measured with `tab`), keeping prefixes, list markers and comment delimiters. */
export function reflowParagraphs(t, max = 80, tab = 4) {
  const eol = paraEol(t);
  return paragraphs(t).map((p, i) => (i % 2 || !p.trim() ? p : blocks(p.split(/\r?\n/)).map((b) => {
    if (b.verbatim !== undefined) return b.verbatim;
    const out = []; let cur = b.first; let lead = b.first;
    for (const w of b.words) {
      if (cur.length > lead.length && width(cur, tab) + 1 + width(w, tab) > max) { out.push(cur); cur = b.hang + w; lead = b.hang; } else cur += (cur.length > lead.length ? ' ' : '') + w;
    }
    out.push(cur); return out.join(eol);
  }).join(eol))).join('');
}
/** Join the lines of each paragraph block into one line; blank lines, list items and comment delimiters are kept. */
export function joinParagraphs(t) {
  const eol = paraEol(t);
  return paragraphs(t).map((p, i) => (i % 2 || !p.trim() ? p : blocks(p.split(/\r?\n/)).map((b) => (b.verbatim !== undefined ? b.verbatim : b.first + b.words.join(' '))).join(eol))).join('');
}
