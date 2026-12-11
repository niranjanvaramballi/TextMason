// Lightweight Java symbol extraction and resolution (FR-L07).
// No JDK / language server: a tolerant lexical parser good enough for navigation.

const IDENT = '[A-Za-z_$][\\w$]*';
const KEYWORDS = new Set(('abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while var record yield sealed permits non-sealed true false null').split(' '));

/** Replace comments, string/char/text-block literals with spaces, keeping offsets and newlines. */
export function stripJava(src) {
  const out = src.split('');
  const blank = (a, b) => { for (let i = a; i < b; i++) if (out[i] !== '\n' && out[i] !== '\r') out[i] = ' '; };
  let i = 0; const n = src.length;
  while (i < n) {
    const c = src[i], d = src[i + 1];
    if (c === '/' && d === '/') { const e = src.indexOf('\n', i); const end = e < 0 ? n : e; blank(i, end); i = end; }
    else if (c === '/' && d === '*') { const e = src.indexOf('*/', i + 2); const end = e < 0 ? n : e + 2; blank(i, end); i = end; }
    else if (c === '"' && d === '"' && src[i + 2] === '"') { const e = src.indexOf('"""', i + 3); const end = e < 0 ? n : e + 3; blank(i, end); i = end; }
    else if (c === '"' || c === "'") {
      let j = i + 1; while (j < n && src[j] !== c && src[j] !== '\n') { if (src[j] === '\\') j++; j++; }
      blank(i, Math.min(n, j + 1)); i = j + 1;
    } else i++;
  }
  return out.join('');
}

function lineStarts(text) { const s = [0]; for (let i = 0; i < text.length; i++) if (text[i] === '\n') s.push(i + 1); return s; }
function posOf(starts, idx) { let lo = 0, hi = starts.length - 1; while (lo < hi) { const m = (lo + hi + 1) >> 1; if (starts[m] <= idx) lo = m; else hi = m - 1; } return { line: lo + 1, column: idx - starts[lo] + 1 }; }

/** Parse a Java source file into package, imports, types and members. */
export function parseJava(src) {
  const text = stripJava(src);
  const starts = lineStarts(text);
  const pkg = (text.match(new RegExp(`\\bpackage\\s+(${IDENT}(?:\\s*\\.\\s*${IDENT})*)\\s*;`)) || [])[1]?.replace(/\s+/g, '') || '';
  const imports = [];
  for (const m of text.matchAll(new RegExp(`\\bimport\\s+(static\\s+)?(${IDENT}(?:\\s*\\.\\s*${IDENT})*)(\\s*\\.\\s*\\*)?\\s*;`, 'g'))) {
    imports.push({ name: m[2].replace(/\s+/g, ''), static: !!m[1], wildcard: !!m[3] });
  }

  // depth at each offset
  const depth = new Int32Array(text.length + 1); let dd = 0;
  for (let i = 0; i < text.length; i++) { depth[i] = dd; if (text[i] === '{') dd++; else if (text[i] === '}') dd = Math.max(0, dd - 1); }
  depth[text.length] = dd;

  // type declarations
  const typeRe = new RegExp(`(@interface|\\b(?:class|interface|enum|record))\\s+(${IDENT})`, 'g');
  const rawTypes = [];
  for (const m of text.matchAll(typeRe)) {
    const before = text.slice(Math.max(0, m.index - 20), m.index).replace(/\s+$/, '');
    if (before.endsWith('.') || before.endsWith('::')) continue; // Foo.class literal
    const nameIdx = m.index + m[0].length - m[2].length;
    const open = text.indexOf('{', nameIdx);
    if (open < 0) continue;
    // a ';' before '{' means it's not a declaration with body (e.g. "new Foo().class;")
    const semi = text.indexOf(';', nameIdx); if (semi >= 0 && semi < open && m[1] !== 'record') continue;
    rawTypes.push({ kind: m[1].replace('@', 'annotation-').replace('annotation-interface', 'annotation'), simple: m[2], nameIdx, open, bodyDepth: depth[open] + 1, close: -1 });
  }
  // find closing brace for each type
  for (const t of rawTypes) { let d = 0; for (let i = t.open; i < text.length; i++) { if (text[i] === '{') d++; else if (text[i] === '}' && --d === 0) { t.close = i; break; } } if (t.close < 0) t.close = text.length; }
  const typeAt = (idx) => { let best = null; for (const t of rawTypes) if (t.open < idx && idx < t.close && (!best || t.open > best.open)) best = t; return best; };
  for (const t of rawTypes) { const parent = typeAt(t.nameIdx); t.parent = parent; }
  const qual = (t) => (t.parent ? qual(t.parent) + '.' : '') + t.simple;
  const types = rawTypes.map((t) => ({ kind: t.kind, simple: t.simple, qualified: qual(t), ...posOf(starts, t.nameIdx), offset: t.nameIdx }));

  // members: methods & fields declared directly in a type body
  const members = [];
  const methodRe = new RegExp(`(${IDENT})\\s*\\(`, 'g');
  for (const m of text.matchAll(methodRe)) {
    const name = m[1]; if (KEYWORDS.has(name)) continue;
    const t = typeAt(m.index); if (!t || depth[m.index] !== t.bodyDepth) continue;
    const prev = text.slice(Math.max(0, m.index - 200), m.index);
    // declaration: preceded by a type / modifier / generic, not by '.', '=', 'new', '(' etc.
    if (!/[\w$>\]]\s+$/.test(prev) || /\bnew\s+$/.test(prev) || /[.=(,!&|?:+\-*/]\s*$/.test(prev)) {
      // constructor: name equals type simple name and preceded by modifier or start of member
      if (!(name === t.simple && /(^|[;{}]|\b(public|protected|private)\b)\s*(@\w+(\([^)]*\))?\s*)*$/.test(prev))) continue;
    }
    if (/\breturn\s+$|\bthrow\s+$/.test(prev)) continue;
    const close = text.indexOf(')', m.index); const after = close >= 0 ? text.slice(close + 1, close + 200) : '';
    if (!/^\s*(throws\s[^{;]+)?[{;]/.test(after) && !/^\s*default\b/.test(after)) continue;
    members.push({ kind: name === t.simple ? 'constructor' : 'method', name, owner: qual(t), ...posOf(starts, m.index), offset: m.index });
  }
  const fieldRe = new RegExp(`(${IDENT})\\s*(?=[=;,])`, 'g');
  for (const m of text.matchAll(fieldRe)) {
    const name = m[1]; if (KEYWORDS.has(name)) continue;
    const t = typeAt(m.index); if (!t || depth[m.index] !== t.bodyDepth) continue;
    const lineStart = text.lastIndexOf('\n', m.index) + 1; const stmtStart = Math.max(lineStart, text.lastIndexOf(';', m.index) + 1, text.lastIndexOf('{', m.index) + 1, text.lastIndexOf('}', m.index) + 1);
    const prefix = text.slice(stmtStart, m.index);
    if (t.kind === 'enum' && /^[\s,]*$/.test(prefix)) { members.push({ kind: 'enumConstant', name, owner: qual(t), ...posOf(starts, m.index), offset: m.index }); continue; }
    const continuation = /,\s*$/.test(prefix) && /^\s*(?:@\w+\s+)*(?:[\w$]+\s+)*[\w$.]+(?:<[^;]*>)?(?:\[\])*\s+[\w$]+/.test(prefix);
    if (!continuation && (!/[\w$>\]]\s+$/.test(prefix) || /[=(]/.test(prefix))) continue;
    members.push({ kind: 'field', name, owner: qual(t), ...posOf(starts, m.index), offset: m.index });
  }
  // enum constants with args/bodies: NAME(…) or NAME {
  for (const t of rawTypes.filter((x) => x.kind === 'enum')) {
    const body = text.slice(t.open + 1, t.close); const end = body.search(/;/); const head = end < 0 ? body : body.slice(0, end);
    for (const m of head.matchAll(new RegExp(`(?:^|,)\\s*(?:@\\w+\\s*)*(${IDENT})\\s*(?=[({,]|$)`, 'g'))) {
      const off = t.open + 1 + m.index + m[0].lastIndexOf(m[1]);
      if (depth[off] !== t.bodyDepth || members.some((x) => x.offset === off)) continue;
      members.push({ kind: 'enumConstant', name: m[1], owner: qual(t), ...posOf(starts, off), offset: off });
    }
  }
  return { package: pkg, imports, types, members };
}

/** Build/maintain a workspace index: file -> parsed info, simpleName -> entries. */
export class JavaIndex {
  constructor() { this.files = new Map(); this.bySimple = new Map(); }
  update(file, src) {
    this.remove(file);
    let info; try { info = parseJava(src); } catch { return; }
    this.files.set(file, info);
    for (const t of info.types) {
      const e = { file, package: info.package, ...t };
      if (!this.bySimple.has(t.simple)) this.bySimple.set(t.simple, []);
      this.bySimple.get(t.simple).push(e);
    }
  }
  remove(file) {
    const info = this.files.get(file); if (!info) return;
    for (const t of info.types) { const arr = this.bySimple.get(t.simple); if (arr) { const f = arr.filter((e) => e.file !== file); if (f.length) this.bySimple.set(t.simple, f); else this.bySimple.delete(t.simple); } }
    this.files.delete(file);
  }
  get size() { return this.files.size; }
}

const fqn = (e) => (e.package ? e.package + '.' : '') + e.qualified;

/**
 * Resolve a type name referenced from `ctx` (parsed current file + its path).
 * `name` may be simple (Foo), nested (Outer.Inner) or fully qualified (a.b.Foo).
 * Returns candidate locations, best first; empty if unresolved.
 */
export function resolveType(name, ctx, index) {
  const parts = name.split('.'); const simple = parts[parts.length - 1];
  const all = index.bySimple.get(simple) || [];
  const local = (ctx.info.types || []).filter((t) => t.qualified === name || t.qualified.endsWith('.' + name) || (parts.length === 1 && t.simple === name));
  if (local.length) return local.map((t) => ({ file: ctx.file, package: ctx.info.package, ...t }));
  if (parts.length > 1) { // qualified reference
    const exact = all.filter((e) => fqn(e) === name || e.qualified === name || fqn(e).endsWith('.' + name));
    if (exact.length) return exact;
  }
  const head = parts[0];
  const explicit = ctx.info.imports.filter((i) => !i.wildcard && !i.static && i.name.split('.').pop() === head);
  for (const imp of explicit) {
    const target = parts.length > 1 ? imp.name + '.' + parts.slice(1).join('.') : imp.name;
    const hit = all.filter((e) => fqn(e) === target); if (hit.length) return hit;
  }
  const samePkg = all.filter((e) => e.package === ctx.info.package && (e.qualified === name || e.qualified === simple));
  if (samePkg.length) return samePkg;
  const wild = ctx.info.imports.filter((i) => i.wildcard && !i.static).map((i) => i.name);
  const viaWild = all.filter((e) => wild.includes(e.package) && e.qualified === name);
  if (viaWild.length) return viaWild;
  const staticNested = ctx.info.imports.filter((i) => i.wildcard).map((i) => i.name); // import a.b.Outer.*;
  const viaNested = all.filter((e) => staticNested.some((p) => fqn(e) === p + '.' + simple));
  if (viaNested.length) return viaNested;
  if (explicit.length) return []; // explicitly imported from outside the workspace (e.g. JDK) – don't guess
  const topLevel = all.filter((e) => e.qualified === name);
  return topLevel.length ? topLevel : all;
}

/** Find a variable/parameter declaration of `name` before `offset` in the file, returning its declared type. */
export function findLocalDeclaration(src, name, offset = src.length) {
  const text = stripJava(src).slice(0, offset);
  const re = new RegExp(`\\b(${IDENT}(?:\\s*\\.\\s*${IDENT})*)(?:\\s*<[^;{}()]*?>)?(?:\\s*\\[\\s*\\])*\\s+(${name.replace(/\$/g, '\\$')})(?=\\s*(?:[=;,):]|\\bin\\b))`, 'g');
  let last = null;
  for (const m of text.matchAll(re)) { const t = m[1].replace(/\s+/g, ''); if (KEYWORDS.has(t) && t !== 'var') continue; if (['return', 'new', 'throw', 'else', 'case'].includes(t)) continue; last = { type: t, offset: m.index + m[0].length - m[2].length }; }
  if (!last) return null;
  if (last.type === 'var') { // BUG-005: infer `var x = new Type(...)` / `var x = (Type) ...`
    const after = text.slice(last.offset + name.length);
    const init = after.match(new RegExp(`^\\s*=\\s*(?:new\\s+(${IDENT}(?:\\s*\\.\\s*${IDENT})*)|\\(\\s*(${IDENT}(?:\\s*\\.\\s*${IDENT})*)\\s*\\))`));
    if (init) last.type = (init[1] || init[2]).replace(/\s+/g, '');
  }
  const starts = lineStarts(src); return { ...last, ...posOf(starts, last.offset) };
}

/**
 * Main entry used by the editor: resolve the identifier under the caret.
 * @param {{file:string, src:string, word:string, qualifier?:string|null, offset:number}} q
 * @param {JavaIndex} index
 * @param {(file:string)=>string|null} readFile  used to parse member owners not yet indexed
 */
export function resolveJavaSymbol(q, index, readFile = () => null) {
  const info = parseJava(q.src); const ctx = { file: q.file, info };
  const results = [];
  const membersOf = (entries) => {
    const out = [];
    for (const e of entries) {
      const finfo = e.file === q.file ? info : index.files.get(e.file) || (readFile(e.file) ? parseJava(readFile(e.file)) : null);
      if (!finfo) continue;
      for (const m of finfo.members) if (m.name === q.word && m.owner === e.qualified) out.push({ file: e.file, ...m });
    }
    return out;
  };
  if (q.qualifier) {
    if (q.qualifier === 'this' || q.qualifier === 'super') {
      const own = info.members.filter((m) => m.name === q.word); if (own.length) return own.map((m) => ({ file: q.file, ...m }));
    }
    // qualifier is a type? (Foo.bar / a.b.Foo)
    let owners = /^[A-Z]/.test(q.qualifier.split('.').pop()) ? resolveType(q.qualifier, ctx, index) : [];
    if (!owners.length) { // qualifier is a variable: find its declared type
      const decl = findLocalDeclaration(q.src, q.qualifier.split('.').pop(), q.offset);
      const fieldDecl = !decl ? info.members.find((m) => m.kind === 'field' && m.name === q.qualifier) : null;
      const typeName = decl?.type || (fieldDecl ? (findLocalDeclaration(q.src, fieldDecl.name, fieldDecl.offset + fieldDecl.name.length + 1) || {}).type : null);
      if (typeName && typeName !== 'var') owners = resolveType(typeName, ctx, index);
    }
    if (owners.length) {
      const mem = membersOf(owners); if (mem.length) return mem;
      // nested type reference Foo.Inner
      const nested = resolveType(owners[0].qualified + '.' + q.word, ctx, index); if (nested.length) return nested;
    }
    const asQualifiedType = resolveType(q.qualifier + '.' + q.word, ctx, index);
    if (asQualifiedType.length) return asQualifiedType;
  }
  // type?
  if (/^[A-Z_$]/.test(q.word) || index.bySimple.has(q.word)) { const t = resolveType(q.word, ctx, index); if (t.length) return t; }
  // local variable / parameter
  const local = findLocalDeclaration(q.src, q.word, q.offset);
  const own0 = local && info.members.find((m) => m.offset === local.offset);
  if (own0) return [{ file: q.file, ...own0 }];
  if (local && local.offset !== q.offset) results.push({ file: q.file, kind: 'local', name: q.word, line: local.line, column: local.column });
  // member of current file (incl. enclosing types)
  const own = info.members.filter((m) => m.name === q.word);
  if (!results.length && own.length) return own.map((m) => ({ file: q.file, ...m }));
  return results;
}
