// Developer utilities (FR-UTIL-004..007, FR-CODE-011/013/014): UUID, Unix time, JSON<->XML, validation, SQL formatting.
// Pure functions shared by the renderer and tests.

/** RFC 4122 version 4 UUID from a random source (defaults to Web Crypto). */
export function uuidv4(rand = (n) => globalThis.crypto.getRandomValues(new Uint8Array(n))) {
  const b = rand(16); b[6] = (b[6] & 0x0f) | 0x40; b[8] = (b[8] & 0x3f) | 0x80;
  const h = [...b].map((x) => x.toString(16).padStart(2, '0')).join('');
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

/** Convert a Unix timestamp (seconds or milliseconds) to ISO, or a date string to Unix seconds. */
export function convertTimestamp(input) {
  const s = String(input).trim();
  if (/^-?\d{1,16}(\.\d+)?$/.test(s)) {
    const n = Number(s); const ms = Math.abs(n) >= 1e12 ? n : n * 1000; const d = new Date(ms);
    if (Number.isNaN(d.getTime())) throw new Error('Timestamp out of range');
    return { kind: 'fromUnix', unit: Math.abs(n) >= 1e12 ? 'ms' : 's', iso: d.toISOString(), seconds: Math.floor(ms / 1000), ms: Math.round(ms), text: d.toISOString() };
  }
  const t = Date.parse(s);
  if (Number.isNaN(t)) throw new Error(`Not a timestamp or date: ${s.slice(0, 40)}`);
  return { kind: 'toUnix', iso: new Date(t).toISOString(), seconds: Math.floor(t / 1000), ms: t, text: String(Math.floor(t / 1000)) };
}

// ------------------------------------------------------------------ JSON validation
/** Validate JSON; on error returns 1-based line/column of the failure. */
export function validateJson(text) {
  try { JSON.parse(text); return { ok: true }; } catch (e) {
    const m = /position (\d+)/.exec(e.message); const lc = /line (\d+) column (\d+)/.exec(e.message);
    let line = 1; let column = 1;
    if (lc) { line = Number(lc[1]); column = Number(lc[2]); } else if (m) ({ line, column } = posToLineCol(text, Number(m[1])));
    else ({ line, column } = posToLineCol(text, jsonErrorOffset(text)));
    return { ok: false, line, column, message: e.message.replace(/^JSON\.parse: /, '') };
  }
}

/** Offset of the first JSON syntax error. WebKit's JSON.parse (macOS, Linux web views) names no position, so scan for it. */
export function jsonErrorOffset(text) {
  let i = 0;
  const ws = () => { while (i < text.length && ' \t\n\r'.includes(text[i])) i++; };
  const fail = () => { throw i; };
  const lit = (w) => { if (text.startsWith(w, i)) i += w.length; else fail(); };
  const str = () => {
    i++;
    while (i < text.length && text[i] !== '"') {
      if (text[i] === '\\') { i++; if (text[i] === 'u') { if (!/^[0-9a-fA-F]{4}$/.test(text.slice(i + 1, i + 5))) fail(); i += 4; } else if (!'"\\/bfnrt'.includes(text[i] ?? 'x')) fail(); } else if (text.charCodeAt(i) < 0x20) fail();
      i++;
    }
    if (text[i] !== '"') fail(); i++;
  };
  const num = () => { const m = /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?/.exec(text.slice(i)); if (!m) fail(); i += m[0].length; };
  const value = () => {
    ws(); const c = text[i];
    if (c === '{') {
      i++; ws(); if (text[i] === '}') { i++; return; }
      for (;;) { ws(); if (text[i] !== '"') fail(); str(); ws(); if (text[i] !== ':') fail(); i++; value(); ws(); if (text[i] === ',') { i++; continue; } if (text[i] === '}') { i++; return; } fail(); }
    }
    if (c === '[') {
      i++; ws(); if (text[i] === ']') { i++; return; }
      for (;;) { value(); ws(); if (text[i] === ',') { i++; continue; } if (text[i] === ']') { i++; return; } fail(); }
    }
    if (c === '"') return str();
    if (c === 't') return lit('true'); if (c === 'f') return lit('false'); if (c === 'n') return lit('null');
    return num();
  };
  try { value(); ws(); return i < text.length ? i : text.length; } catch (at) { return Math.min(at, text.length); }
}
function posToLineCol(text, pos) { const before = text.slice(0, pos).split(/\r\n|\r|\n/); return { line: before.length, column: before[before.length - 1].length + 1 }; }

// ------------------------------------------------------------------ XML parsing (well-formedness subset of XML 1.0)
const ENT = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" };
const decodeEnt = (s, at) => {
  if (/&(?!#x[0-9a-fA-F]+;|#\d+;|\w+;)/.test(s)) throw xmlError('Unescaped "&" (use &amp;)', at);
  return s.replace(/&(#x[0-9a-fA-F]+|#\d+|\w+);/g, (m, e) => {
    if (e[0] === '#') { const cp = e[1] === 'x' ? parseInt(e.slice(2), 16) : Number(e.slice(1)); if (cp < 1 || cp > 0x10ffff) throw xmlError(`Invalid character reference ${m}`, at); return String.fromCodePoint(cp); }
    if (!(e in ENT)) throw xmlError(`Unknown entity &${e};`, at);
    return ENT[e];
  });
};
function xmlError(message, pos) { const e = new Error(message); e.pos = pos; return e; }
const NAME = /^[\p{L}_:][\p{L}\p{N}._:\u00B7-]*/u;

/** Parse XML into {type:'element', name, attrs, children} (text nodes are strings). Throws with .pos on error. */
export function parseXml(text) {
  let i = 0; const stack = [{ name: '#document', children: [] }]; let root = null;
  const top = () => stack[stack.length - 1];
  if (text.charCodeAt(0) === 0xfeff) i = 1;
  while (i < text.length) {
    if (text[i] !== '<') {
      const j = text.indexOf('<', i); const end = j < 0 ? text.length : j; const raw = text.slice(i, end);
      if (stack.length === 1) { if (raw.trim()) throw xmlError('Text outside the root element', i); } else if (raw) top().children.push(decodeEnt(raw, i));
      i = end; continue;
    }
    if (text.startsWith('<!--', i)) { const j = text.indexOf('-->', i + 4); if (j < 0) throw xmlError('Unterminated comment', i); i = j + 3; continue; }
    if (text.startsWith('<![CDATA[', i)) { const j = text.indexOf(']]>', i); if (j < 0) throw xmlError('Unterminated CDATA section', i); if (stack.length === 1) throw xmlError('CDATA outside the root element', i); top().children.push(text.slice(i + 9, j)); i = j + 3; continue; }
    if (text.startsWith('<?', i)) { const j = text.indexOf('?>', i); if (j < 0) throw xmlError('Unterminated processing instruction', i); i = j + 2; continue; }
    if (text.startsWith('<!', i)) { // DOCTYPE, possibly with an internal subset [ ... ]
      let j = i + 2; let depth = 0; let q = null;
      for (; j < text.length; j++) { const ch = text[j]; if (q) { if (ch === q) q = null; } else if (ch === '"' || ch === "'") q = ch; else if (ch === '[') depth++; else if (ch === ']') depth--; else if (ch === '>' && depth <= 0) break; }
      if (j >= text.length) throw xmlError('Unterminated declaration', i); i = j + 1; continue;
    }
    if (text[i + 1] === '/') {
      const m = NAME.exec(text.slice(i + 2)); if (!m) throw xmlError('Malformed closing tag', i);
      const open = top(); if (stack.length === 1 || open.name !== m[0]) throw xmlError(`Closing tag </${m[0]}> does not match ${stack.length === 1 ? 'any open element' : `<${open.name}>`}`, i);
      const j = text.indexOf('>', i); if (j < 0 || text.slice(i + 2 + m[0].length, j).trim()) throw xmlError('Malformed closing tag', i);
      stack.pop(); i = j + 1; continue;
    }
    const m = NAME.exec(text.slice(i + 1)); if (!m) throw xmlError('Malformed start tag', i);
    if (stack.length === 1 && root) throw xmlError('Only one root element is allowed', i);
    const node = { type: 'element', name: m[0], attrs: {}, children: [] }; let p = i + 1 + m[0].length;
    for (;;) {
      const ws = /^\s*/.exec(text.slice(p))[0].length; p += ws;
      if (text.startsWith('/>', p)) { p += 2; top().children.push(node); if (stack.length === 1) root = node; break; }
      if (text[p] === '>') { p++; top().children.push(node); if (stack.length === 1) root = node; stack.push(node); break; }
      if (p >= text.length) throw xmlError(`Unterminated start tag <${m[0]}>`, i);
      const am = /^([\p{L}_:][\p{L}\p{N}._:\u00B7-]*)\s*=\s*("([^"<]*)"|'([^'<]*)')/u.exec(text.slice(p));
      if (!am || !ws) throw xmlError(`Malformed attribute in <${m[0]}>`, p);
      if (am[1] in node.attrs) throw xmlError(`Duplicate attribute "${am[1]}"`, p);
      node.attrs[am[1]] = decodeEnt(am[3] ?? am[4], p); p += am[0].length;
    }
    i = p;
  }
  if (stack.length > 1) throw xmlError(`Element <${top().name}> is not closed`, text.length);
  if (!root) throw xmlError('No root element', 0);
  return root;
}

export function validateXml(text) {
  try { parseXml(text); return { ok: true }; } catch (e) { return { ok: false, message: e.message, ...posToLineCol(text, e.pos ?? 0) }; }
}

/** XML -> JSON value: attributes as "@name", mixed text as "#text", repeated children as arrays. */
export function xmlToJson(text, indent = 2) {
  const conv = (n, depth = 0) => {
    if (depth > 500) throw new Error('XML is nested too deeply to convert (more than 500 levels)');
    const kids = n.children.filter((c) => typeof c !== 'string'); const txt = n.children.filter((c) => typeof c === 'string').join('').trim();
    if (!kids.length && !Object.keys(n.attrs).length) return txt;
    const o = {}; for (const [k, v] of Object.entries(n.attrs)) o['@' + k] = v;
    const multi = new Set();
    for (const c of kids) { const v = conv(c, depth + 1); if (!Object.hasOwn(o, c.name)) Object.defineProperty(o, c.name, { value: v, enumerable: true, writable: true, configurable: true }); else { if (!multi.has(c.name)) { o[c.name] = [o[c.name]]; multi.add(c.name); } o[c.name].push(v); } }
    if (txt) o['#text'] = txt;
    return o;
  };
  const r = parseXml(text); return JSON.stringify({ [r.name]: conv(r) }, null, indent);
}

const escXml = (s, attr = false) => String(s).replace(attr ? /[&<>"]/g : /[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const safeName = (k) => { const n = String(k).replace(/[^\p{L}\p{N}._:-]/gu, '_'); return NAME.test(n) ? n : '_' + n; };

/** JSON -> XML. A single top-level key becomes the root element; otherwise <root> wraps the value. */
export function jsonToXml(text, indent = '  ') {
  const value = JSON.parse(text);
  const el = (name, v, depth) => {
    const pad = indent.repeat(depth); const tag = safeName(name);
    if (Array.isArray(v)) return v.map((x) => el(name, x, depth)).join('\n');
    if (v === null || typeof v !== 'object') return `${pad}<${tag}>${escXml(v ?? '')}</${tag}>`;
    const attrs = Object.entries(v).filter(([k]) => k.startsWith('@')).map(([k, x]) => ` ${safeName(k.slice(1))}="${escXml(x, true)}"`).join('');
    const kids = Object.entries(v).filter(([k]) => !k.startsWith('@') && k !== '#text');
    const t = '#text' in v ? escXml(v['#text']) : '';
    if (!kids.length) return `${pad}<${tag}${attrs}${t ? `>${t}</${tag}>` : '/>'}`;
    return `${pad}<${tag}${attrs}>${t ? '\n' + pad + indent + t : ''}\n${kids.map(([k, x]) => el(k, x, depth + 1)).join('\n')}\n${pad}</${tag}>`;
  };
  const keys = value && typeof value === 'object' && !Array.isArray(value) ? Object.keys(value) : [];
  const body = keys.length === 1 && !Array.isArray(value[keys[0]]) ? el(keys[0], value[keys[0]], 0) : el('root', Array.isArray(value) ? { item: value } : value, 0);
  return `<?xml version="1.0" encoding="UTF-8"?>\n${body}\n`;
}

// ------------------------------------------------------------------ SQL formatting
const CLAUSES = ['SELECT', 'FROM', 'WHERE', 'GROUP BY', 'ORDER BY', 'HAVING', 'LIMIT', 'OFFSET', 'UNION ALL', 'UNION', 'EXCEPT', 'INTERSECT', 'INSERT INTO', 'VALUES', 'UPDATE', 'SET', 'DELETE FROM', 'RETURNING', 'WITH',
  'LEFT OUTER JOIN', 'RIGHT OUTER JOIN', 'FULL OUTER JOIN', 'LEFT JOIN', 'RIGHT JOIN', 'INNER JOIN', 'FULL JOIN', 'CROSS JOIN', 'JOIN'];
const KEYWORDS = new Set(('select from where group by order having limit offset union all except intersect insert into values update set delete returning with left right full outer inner cross join on and or not null is in exists between like as distinct case when then else end asc desc create table view index drop alter add primary key foreign references default unique check count sum avg min max coalesce cast').split(' '));

const FUNCS = new Set(['count', 'sum', 'avg', 'min', 'max', 'coalesce', 'cast']);

/** Tokenise SQL keeping strings, quoted identifiers and comments intact. */
export function sqlTokens(sql) {
  const re = /(--[^\n]*|\/\*[\s\S]*?\*\/|'(?:[^']|'')*'?|"(?:[^"]|"")*"?|`[^`]*`?|\[[^\]]*\]?|\s+|::|[$:@][\w$]+|0x[0-9a-fA-F]+|\d[\w.]*|[A-Za-z_][\w$]*|<>|!=|<=|>=|\|\||.)/g;
  return sql.match(re) || [];
}

export function formatSql(sql, { indent = '  ', uppercase = true } = {}) {
  const toks = sqlTokens(sql).filter((t) => !/^\s+$/.test(t)); const out = []; let line = ''; let depth = 0; const subq = [];
  const nl = (extra = 0) => { if (line.trim()) out.push(line.replace(/\s+$/, '')); line = indent.repeat(Math.max(0, depth + extra)); };
  let clause = '';
  for (let n = 0; n < toks.length; n++) {
    const t = toks[n]; const up = t.toUpperCase();
    // multi-word clause match
    let matched = null;
    for (const c of CLAUSES) { const parts = c.split(' '); if (parts.every((p, k) => (toks[n + k] || '').toUpperCase() === p)) { matched = c; break; } }
    if (matched) { nl(); line += uppercase ? matched : toks.slice(n, n + matched.split(' ').length).join(' '); line += ' '; clause = matched; n += matched.split(' ').length - 1; continue; }
    if (up === 'AND' || up === 'OR') { if (clause === 'WHERE' || clause === 'HAVING' || clause.endsWith('JOIN')) { nl(1); } line += (uppercase ? up : t) + ' '; continue; }
    if (t === '(' && clause !== 'INSERT INTO' && /^[A-Za-z_][\w$]*$/.test(toks[n - 1] || '') && (!KEYWORDS.has(toks[n - 1].toLowerCase()) || FUNCS.has(toks[n - 1].toLowerCase()))) line = line.replace(/ $/, '');
    if (t === '(') { const isSub = /^(SELECT|WITH)$/i.test(toks[n + 1] || ''); subq.push(isSub); line += '('; if (isSub) { depth++; } continue; }
    if (t === ')') { if (subq.pop()) { depth--; nl(); } line = line.replace(/ $/, '') + ') '; continue; }
    if (t === ',') { line = line.replace(/ $/, '') + ','; if (clause === 'SELECT' || clause === 'GROUP BY' || clause === 'ORDER BY' || clause === 'SET') nl(1); else line += ' '; continue; }
    if (t === ';') { line = line.replace(/ $/, '') + ';'; nl(); out.push(''); clause = ''; continue; }
    if (t === '.' || t === '::') { line = line.replace(/ $/, '') + t; continue; }
    if (t.startsWith('--')) { const lead = /^ */.exec(line)[0]; line += t; nl(); line = lead; continue; } // a line comment ends the line
    const word = /^[A-Za-z_]/.test(t) && KEYWORDS.has(t.toLowerCase()) && uppercase ? up : t;
    line += word + ' ';
  }
  nl();
  while (out.length && out[out.length - 1] === '') out.pop();
  return out.join('\n') + '\n';
}
