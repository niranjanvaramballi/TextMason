// Indexer engine (pure Node): Find in Files, Java symbol index, Large File Viewer indexing.
// Messages are emitted through an injectable `send` so the engine is testable without Electron.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { decode, isBinary, detectEncoding } from '../core/encoding.mjs';
import { JavaIndex, resolveJavaSymbol } from '../core/javaSymbols.mjs';
import { globToRegExp, parseGitignore } from './globs.mjs';

let send = () => {};
export const setSender = (fn) => { send = fn; };
export const cancelled = new Set();
const yieldLoop = () => new Promise((r) => setImmediate(r));

// ---------------------------------------------------------------- walking
export async function* walk(root, { exclude = [], useGitignore = true, include = [], excludeGlobs = [], includeHidden = true }) {
  const excludeNames = new Set(exclude);
  const inc = include.map(globToRegExp); const exc = excludeGlobs.map(globToRegExp);
  const stack = [{ dir: root, ignores: [] }];
  while (stack.length) {
    const { dir, ignores } = stack.pop();
    let entries; try { entries = await fsp.readdir(dir, { withFileTypes: true }); } catch { continue; }
    let localIgnores = ignores;
    if (useGitignore && entries.some((e) => e.name === '.gitignore')) {
      try { localIgnores = [...ignores, parseGitignore(await fsp.readFile(path.join(dir, '.gitignore'), 'utf8'), dir)]; } catch { /* unreadable */ }
    }
    for (const e of entries) {
      const full = path.join(dir, e.name);
      if (excludeNames.has(e.name)) continue;
      if (!includeHidden && e.name.startsWith('.')) continue; // FR-SRCH-019
      const rel = path.relative(root, full).split(path.sep).join('/');
      if (localIgnores.some((ig) => ig(full, e.isDirectory()))) continue;
      if (exc.some((r) => r.test(rel) || r.test(e.name))) continue;
      if (e.isDirectory()) stack.push({ dir: full, ignores: localIgnores });
      else if (e.isFile()) { if (inc.length && !inc.some((r) => r.test(rel) || r.test(e.name))) continue; yield full; }
    }
  }
}

// ---------------------------------------------------------------- search (FR-S03/S04)
export function buildMatcher(q) {
  let src = q.isRegex ? q.query : q.query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (q.wholeWord) src = `(?<![\\p{L}\\p{N}_])(?:${src})(?![\\p{L}\\p{N}_])`;
  return new RegExp(src, 'gu' + (q.matchCase ? '' : 'i') + (q.multiline ? 'm' : ''));
}
export const expandEnv = (p) => p.replace(/%([^%]+)%/g, (m, v) => process.env[v] ?? m).replace(/\$\{?([A-Za-z_]\w*)\}?/g, (m, v) => process.env[v] ?? m).replace(/^~(?=$|[\\/])/, process.env.HOME || process.env.USERPROFILE || '~');
export async function search(id, q) {
  q.folders = (q.folders || []).map(expandEnv);
  const max = q.maxResults || 20000; let count = 0; let files = 0; let batch = []; let last = Date.now();
  const flush = () => { if (batch.length) send({ id, type: 'batch', results: batch }); batch = []; last = Date.now(); };
  let re;
  try { re = buildMatcher(q); } catch (e) { cancelled.delete(id); return send({ id, type: 'error', message: 'Invalid regular expression: ' + e.message.replace(/^Invalid regular expression: /, '') }); } // BUG-001
  try {
    for (const folder of q.folders) {
      for await (const file of walk(folder, q)) {
        if (cancelled.has(id)) break;
        files++;
        let st; try { st = await fsp.stat(file); } catch { continue; }
        if (st.size > (q.maxFileSize || 64 * 1024 * 1024)) continue;
        let buf; try { buf = await fsp.readFile(file); } catch { continue; }
        if (isBinary(buf)) continue;
        const text = decode(buf, null, q.fallbackEncoding).text;
        const lines = text.split(/\r\n|\r|\n/); const matches = [];
        for (let i = 0; i < lines.length && count < max; i++) {
          re.lastIndex = 0; const line = lines[i]; let m;
          while ((m = re.exec(line))) {
            matches.push({ line: i + 1, column: m.index + 1, length: m[0].length, text: line.length > 400 ? line.slice(Math.max(0, m.index - 100), m.index + 300) : line, offsetInText: line.length > 400 ? Math.min(100, m.index) : m.index });
            count++; if (m[0].length === 0) re.lastIndex++; if (count >= max) break;
          }
        }
        if (matches.length) batch.push({ file, matches });
        if (batch.length >= 50 || Date.now() - last > 60) flush();
        if (count >= max) break;
        if (files % 200 === 0) await yieldLoop();
      }
      if (count >= max || cancelled.has(id)) break;
    }
    flush(); send({ id, type: 'done', count, files, truncated: count >= max, cancelled: cancelled.has(id) });
  } catch (e) { flush(); send({ id, type: 'error', message: e.message }); }
  cancelled.delete(id);
}

// ---------------------------------------------------------------- java index (FR-L07)
export const javaIndex = new JavaIndex(); let javaRoot = null; let javaCachePath = null; const javaMeta = new Map(); // file -> {mtime,size}
export async function indexJava(id, { root, exclude, cacheFile }) {
  javaRoot = root; javaCachePath = cacheFile;
  let cache = {}; try { cache = JSON.parse(await fsp.readFile(cacheFile, 'utf8')); if (cache.root !== root) cache = {}; } catch { /* no cache */ }
  const cached = cache.files || {};
  const t0 = Date.now(); let n = 0;
  for (const f of [...javaIndex.files.keys()]) javaIndex.remove(f);
  for await (const file of walk(root, { exclude: ['.git', 'node_modules', ...(exclude || [])], useGitignore: false, include: ['**/*.java', '*.java'] })) {
    n++;
    try {
      const st = await fsp.stat(file); const c = cached[file];
      if (c && c.mtime === st.mtimeMs && c.size === st.size) { javaIndex.updateParsed(file, c.info); }
      else javaIndex.update(file, await fsp.readFile(file, 'utf8'));
      javaMeta.set(file, { mtime: st.mtimeMs, size: st.size });
    } catch { /* unreadable */ }
    if (n % 300 === 0) { send({ id, type: 'progress', files: n }); await yieldLoop(); }
  }
  send({ id, type: 'done', files: n, ms: Date.now() - t0 });
  saveJavaCache();
}
let saveTimer = null;
export function saveJavaCache() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => {
    if (!javaCachePath) return; const files = {};
    for (const [f, info] of javaIndex.files) { const m = javaMeta.get(f); if (m) files[f] = { ...m, info }; }
    fsp.writeFile(javaCachePath, JSON.stringify({ root: javaRoot, files })).catch(() => {});
  }, 2000);
}
JavaIndex.prototype.updateParsed = function (file, info) {
  this.remove(file); this.files.set(file, info);
  for (const t of info.types) { const e = { file, package: info.package, ...t }; if (!this.bySimple.has(t.simple)) this.bySimple.set(t.simple, []); this.bySimple.get(t.simple).push(e); }
};

// ---------------------------------------------------------------- large file viewer (FR-B02)
export const LINES_PER_CHECKPOINT = 1024; export const large = new Map();
export async function largeOpen(id, { file }) {
  const fh = await fsp.open(file, 'r'); const st = await fh.stat();
  const sample = Buffer.alloc(Math.min(65536, st.size)); await fh.read(sample, 0, sample.length, 0);
  let enc = detectEncoding(sample, 'latin1', true); if (enc === 'utf8bom') enc = 'utf8';
  const doc = { fh, size: st.size, enc, checkpoints: [0], lines: null, indexed: false, avgLine: 80 };
  large.set(id, doc);
  // estimate average line length from sample
  const nl = sample.reduce((a, b) => a + (b === 10), 0); doc.avgLine = nl ? sample.length / nl : sample.length || 80;
  send({ id, type: 'opened', size: st.size, encoding: enc, estimatedLines: Math.max(1, Math.round(st.size / doc.avgLine)) });
  // background index
  const CH = 4 * 1024 * 1024; const buf = Buffer.alloc(CH); let pos = 0; let line = 0; let lastReport = 0;
  while (pos < st.size) {
    if (!large.has(id)) return;
    const { bytesRead } = await fh.read(buf, 0, CH, pos); if (!bytesRead) break;
    for (let i = 0; i < bytesRead; i++) if (buf[i] === 10) { line++; if (line % LINES_PER_CHECKPOINT === 0) doc.checkpoints.push(pos + i + 1); }
    pos += bytesRead;
    if (Date.now() - lastReport > 200) { lastReport = Date.now(); send({ id, type: 'progress', bytes: pos, size: st.size, lines: line }); }
    await yieldLoop();
  }
  doc.lines = line + 1; doc.indexed = true;
  send({ id, type: 'indexed', lines: doc.lines });
}
export async function readLinesFrom(doc, startOffset, skip, count) {
  const out = []; const CH = 1024 * 1024; const buf = Buffer.alloc(CH); let pos = startOffset; let carry = Buffer.alloc(0); let skipped = 0; let discarding = false;
  const emit = (bytes, truncated) => { if (skipped < skip) skipped++; else out.push(decodeLine(bytes, doc.enc) + (truncated ? ' …[line truncated]' : '')); };
  while (out.length < count && pos < doc.size) {
    const { bytesRead } = await doc.fh.read(buf, 0, CH, pos); if (!bytesRead) break; pos += bytesRead;
    const data = Buffer.concat([carry, buf.subarray(0, bytesRead)]); let s = 0;
    for (let i = 0; i < data.length && out.length < count; i++) {
      if (data[i] !== 10) continue;
      if (discarding) discarding = false; // BUG-009: end of an over-long line that was already emitted (truncated)
      else emit(data.subarray(s, i), false);
      s = i + 1;
    }
    carry = discarding ? Buffer.alloc(0) : Buffer.from(data.subarray(s));
    if (carry.length > 1024 * 1024) { emit(carry.subarray(0, 4096), true); carry = Buffer.alloc(0); discarding = true; }
  }
  if (out.length < count && carry.length && pos >= doc.size && !discarding) emit(carry, false);
  return out;
}
const decodeLine = (b, enc) => { let s = decode(Buffer.from(b), enc === 'latin1' ? 'iso88591' : enc).text; if (s.endsWith('\r')) s = s.slice(0, -1); return s.length > 10000 ? s.slice(0, 10000) + ' …' : s; };
export async function largeLines(id, { doc: did, start, count }) {
  const doc = large.get(did); if (!doc) return send({ id, type: 'error', message: 'closed' });
  const ckIdx = Math.min(Math.floor((start - 1) / LINES_PER_CHECKPOINT), doc.checkpoints.length - 1);
  let offset = doc.checkpoints[ckIdx]; let skip = start - 1 - ckIdx * LINES_PER_CHECKPOINT; let estimated = false;
  if (!doc.indexed && ckIdx < Math.floor((start - 1) / LINES_PER_CHECKPOINT)) { // beyond indexed region: estimate offset
    offset = Math.min(doc.size - 1, Math.floor((start - 1) * doc.avgLine)); estimated = true; skip = 0;
    if (offset > 0) { // align to next line start
      const b = Buffer.alloc(65536); const { bytesRead } = await doc.fh.read(b, 0, b.length, offset); const nlI = b.subarray(0, bytesRead).indexOf(10); offset = nlI >= 0 ? offset + nlI + 1 : offset;
    }
  }
  const lines = await readLinesFrom(doc, offset, skip, count);
  send({ id, type: 'lines', lines, start, estimated });
}
export async function largeSearch(id, { doc: did, query, isRegex, matchCase, max = 1000 }) {
  const doc = large.get(did); if (!doc) return;
  const re = new RegExp(isRegex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), matchCase ? '' : 'i');
  const CH = 4 * 1024 * 1024; const buf = Buffer.alloc(CH); let pos = 0; let line = 1; let carry = Buffer.alloc(0); const hits = [];
  while (pos < doc.size && hits.length < max && !cancelled.has(id)) {
    const { bytesRead } = await doc.fh.read(buf, 0, CH, pos); if (!bytesRead) break; pos += bytesRead;
    const data = Buffer.concat([carry, buf.subarray(0, bytesRead)]); let s = 0;
    for (let i = 0; i < data.length; i++) if (data[i] === 10) { const t = decodeLine(data.subarray(s, i), doc.enc); if (re.test(t)) { hits.push({ line, text: t.slice(0, 300) }); if (hits.length >= max) break; } line++; s = i + 1; }
    carry = Buffer.from(data.subarray(s));
    send({ id, type: 'progress', bytes: pos, size: doc.size, hits: hits.length });
    await yieldLoop();
  }
  send({ id, type: 'done', hits, truncated: hits.length >= max });
  cancelled.delete(id);
}


export function javaUpdate(file, text) {
  if (text == null) javaIndex.remove(file);
  else { javaIndex.update(file, text); try { const st = fs.statSync(file); javaMeta.set(file, { mtime: st.mtimeMs, size: st.size }); } catch { /* unsaved */ } saveJavaCache(); }
}
export function javaResolve(query) {
  const r = resolveJavaSymbol(query, javaIndex, (f) => { try { return fs.readFileSync(f, 'utf8'); } catch { return null; } });
  return r.slice(0, 50).map(({ file, line, column, kind, name, simple, qualified, owner, package: pkg }) => ({ file, line, column, kind, name: name || simple, qualified, owner, package: pkg }));
}
export async function largeClose(docId) { const d = large.get(docId); if (d) { large.delete(docId); await d.fh.close(); } }
