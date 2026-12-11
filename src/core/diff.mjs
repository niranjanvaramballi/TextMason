// Line, word and character diff engine (FR-DIFF-001..030). Pure functions; no DOM, no Node APIs.
// Algorithm: common prefix/suffix trimming + Myers O(ND) shortest edit script (Myers 1986, public algorithm).

const DEFAULT_MAX_D = 2000;

/** Split text into lines, keeping each line's terminator separately. */
export function splitWithEol(text) {
  const lines = []; const eols = [];
  const re = /\r\n|\r|\n/g; let last = 0; let m;
  while ((m = re.exec(text))) { lines.push(text.slice(last, m.index)); eols.push(m[0]); last = m.index + m[0].length; }
  if (last < text.length || lines.length === 0) { lines.push(text.slice(last)); eols.push(''); }
  return { lines, eols };
}

/** Comparison key for a line under the given ignore options. */
export function lineKey(line, eol = '', { ignoreCase = false, ignoreWhitespace = false, ignoreEol = true } = {}) {
  let k = line;
  if (ignoreWhitespace) k = k.replace(/\s+/g, ' ').trim();
  if (ignoreCase) k = k.toLowerCase();
  return ignoreEol ? k : k + '\u0000' + eol;
}

/**
 * Matched index pairs [[i, j], ...] of a longest common subsequence of a and b (arrays of comparable keys).
 * If the edit distance exceeds maxD the unmatched middle is reported as one replaced block (bounded memory).
 */
export function matchSequences(a, b, { maxD = DEFAULT_MAX_D } = {}) {
  const pairs = [];
  let pre = 0; while (pre < a.length && pre < b.length && a[pre] === b[pre]) { pairs.push([pre, pre]); pre++; }
  let suf = 0; while (suf < a.length - pre && suf < b.length - pre && a[a.length - 1 - suf] === b[b.length - 1 - suf]) suf++;
  const A = a.slice(pre, a.length - suf); const B = b.slice(pre, b.length - suf);
  for (const [i, j] of matchMiddle(A, B, maxD)) pairs.push([i + pre, j + pre]);
  for (let s = suf; s > 0; s--) pairs.push([a.length - s, b.length - s]);
  return pairs;
}

// Myers when the edit distance is small; otherwise split on lines that are unique in both sides (longest increasing
// run of such anchors) and diff the gaps between them. Only gaps that still exceed maxD become one replaced block.
function matchMiddle(a, b, maxD) {
  const m = myers(a, b, maxD); if (m) return m;
  const anchors = uniqueAnchors(a, b); if (!anchors.length) return [];
  const out = []; let pa = 0; let pb = 0;
  for (const [i, j] of [...anchors, [a.length, b.length]]) {
    for (const [x, y] of myers(a.slice(pa, i), b.slice(pb, j), maxD) || []) out.push([x + pa, y + pb]);
    if (i < a.length) out.push([i, j]);
    pa = i + 1; pb = j + 1;
  }
  return out;
}
function uniqueAnchors(a, b) {
  const count = new Map();
  for (const x of a) { const c = count.get(x) || [0, 0, -1]; c[0]++; count.set(x, c); }
  for (let j = 0; j < b.length; j++) { const c = count.get(b[j]); if (c) { c[1]++; c[2] = j; } }
  const cand = []; for (let i = 0; i < a.length; i++) { const c = count.get(a[i]); if (c[0] === 1 && c[1] === 1) cand.push([i, c[2]]); }
  // longest increasing subsequence on the b index (patience sorting)
  const tails = []; const prev = new Array(cand.length);
  for (let k = 0; k < cand.length; k++) {
    let lo = 0; let hi = tails.length; while (lo < hi) { const mid = (lo + hi) >> 1; if (cand[tails[mid]][1] < cand[k][1]) lo = mid + 1; else hi = mid; }
    prev[k] = lo ? tails[lo - 1] : -1; tails[lo] = k;
  }
  const res = []; for (let k = tails.length ? tails[tails.length - 1] : -1; k >= 0; k = prev[k]) res.push(cand[k]);
  return res.reverse();
}

function myers(a, b, maxD) {
  const n = a.length; const m = b.length;
  if (!n || !m) return [];
  const max = n + m; const off = max + 1; const v = new Int32Array(2 * max + 3); const trace = [];
  for (let d = 0; d <= max; d++) {
    if (d > maxD) return null;
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[off + k - 1] < v[off + k + 1]) ? v[off + k + 1] : v[off + k - 1] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) { x++; y++; }
      v[off + k] = x;
      if (x >= n && y >= m) { trace.push(v.slice(off - d, off + d + 1)); return backtrack(trace, n, m); }
    }
    trace.push(v.slice(off - d, off + d + 1));
  }
  /* node:coverage ignore next */
  return null;
}

function backtrack(trace, n, m) {
  const out = []; let x = n; let y = m;
  for (let d = trace.length - 1; d > 0; d--) {
    const prev = trace[d - 1]; const at = (k) => prev[k + d - 1];
    const k = x - y;
    const pk = k === -d || (k !== d && at(k - 1) < at(k + 1)) ? k + 1 : k - 1;
    const px = at(pk); const py = px - pk;
    while (x > px && y > py) { out.push([x - 1, y - 1]); x--; y--; }
    x = px; y = py;
  }
  while (x > 0 && y > 0) { out.push([x - 1, y - 1]); x--; y--; }
  return out.reverse();
}

/**
 * Hunks between line arrays: [{type:'equal'|'insert'|'delete'|'replace'|'blank', aStart, aEnd, bStart, bEnd}] (end exclusive).
 * With ignoreBlank, differences made only of blank lines become 'blank' hunks, which are not counted as changes.
 */
export function diffLines(aText, bText, opts = {}) {
  const A = splitWithEol(aText); const B = splitWithEol(bText);
  return { a: A.lines, b: B.lines, hunks: hunksFor(A, B, opts) };
}

export function hunksFor(A, B, opts = {}) {
  const blank = (s) => !s.trim();
  const ka = A.lines.map((l, i) => lineKey(l, A.eols[i], opts)); const kb = B.lines.map((l, i) => lineKey(l, B.eols[i], opts));
  // a missing final newline is a difference even when CRLF/LF differences are ignored (not when blank lines are)
  const lastA = A.lines.length - 1; const lastB = B.lines.length - 1;
  if (!opts.ignoreBlank && !A.eols[lastA] !== !B.eols[lastB]) { if (!A.eols[lastA]) ka[lastA] += '\u0001no-eol'; else kb[lastB] += '\u0001no-eol'; }
  let ia = ka.map((_, i) => i); let ib = kb.map((_, i) => i);
  if (opts.ignoreBlank) { ia = ia.filter((i) => !blank(A.lines[i])); ib = ib.filter((i) => !blank(B.lines[i])); }
  const pairs = matchSequences(ia.map((i) => ka[i]), ib.map((i) => kb[i]), opts).map(([i, j]) => [ia[i], ib[j]]);
  const hunks = []; let pa = 0; let pb = 0;
  const gap = (ea, eb) => {
    if (ea === pa && eb === pb) return;
    if (opts.ignoreBlank && A.lines.slice(pa, ea).every(blank) && B.lines.slice(pb, eb).every(blank)) { hunks.push({ type: 'blank', aStart: pa, aEnd: ea, bStart: pb, bEnd: eb }); return; }
    hunks.push({ type: ea === pa ? 'insert' : eb === pb ? 'delete' : 'replace', aStart: pa, aEnd: ea, bStart: pb, bEnd: eb });
  };
  for (const [i, j] of pairs) { gap(i, j); pushEq(hunks, i, i + 1, j, j + 1); pa = i + 1; pb = j + 1; }
  gap(A.lines.length, B.lines.length);
  return hunks;
}
function pushEq(hunks, a0, a1, b0, b1) {
  const last = hunks[hunks.length - 1];
  if (last && last.type === 'equal' && last.aEnd === a0 && last.bEnd === b0) { last.aEnd = a1; last.bEnd = b1; } else hunks.push({ type: 'equal', aStart: a0, aEnd: a1, bStart: b0, bEnd: b1 });
}

/** Counts of added, deleted and modified lines, plus number of change blocks. */
export function diffStats(hunks) {
  const s = { added: 0, deleted: 0, modified: 0, changes: 0 };
  for (const h of hunks) {
    if (h.type === 'equal' || h.type === 'blank') continue; s.changes++;
    const la = h.aEnd - h.aStart; const lb = h.bEnd - h.bStart; const mod = Math.min(la, lb);
    s.modified += mod; s.deleted += la - mod; s.added += lb - mod;
  }
  return s;
}

/** Word-level (or character-level when mode='char') segments: [{type:'equal'|'del'|'ins', text}]. */
export function diffInline(a, b, { mode = 'word', ignoreCase = false } = {}) {
  const tok = (s) => (mode === 'char' ? [...s] : s.match(/\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]/gu) || []);
  const ta = tok(a); const tb = tok(b); const key = (t) => (ignoreCase ? t.toLowerCase() : t);
  const pairs = matchSequences(ta.map(key), tb.map(key), { maxD: 4000 });
  const out = []; let pa = 0; let pb = 0;
  const push = (type, text) => { if (!text) return; const l = out[out.length - 1]; if (l && l.type === type) l.text += text; else out.push({ type, text }); };
  for (const [i, j] of [...pairs, [ta.length, tb.length]]) {
    push('del', ta.slice(pa, i).join('')); push('ins', tb.slice(pb, j).join(''));
    if (i < ta.length) push('equal', tb[j]);
    pa = i + 1; pb = j + 1;
  }
  return out;
}

const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

/** Self-contained HTML comparison report (FR-DIFF-027). context < 0 shows every line. */
export function htmlReport(aName, bName, aText, bText, opts = {}) {
  const { context = 3, inline = 'word' } = opts;
  const { a, b, hunks } = diffLines(aText, bText, opts); const st = diffStats(hunks);
  const rows = [];
  const row = (cls, na, la, nb, lb) => rows.push(`<tr class="${cls}"><td class="n">${na ?? ''}</td><td class="t">${la}</td><td class="n">${nb ?? ''}</td><td class="t">${lb}</td></tr>`);
  hunks.forEach((h, hi) => {
    if (h.type === 'equal') {
      const len = h.aEnd - h.aStart; const head = hi === 0 ? 0 : context; const tail = hi === hunks.length - 1 ? 0 : context;
      const showAll = context < 0 || len <= head + tail + 1;
      for (let k = 0; k < len; k++) {
        if (!showAll && k >= head && k < len - tail) { if (k === head) row('skip', '', `⋯ ${len - head - tail} unchanged line(s)`, '', ''); continue; }
        row('eq', h.aStart + k + 1, esc(a[h.aStart + k]), h.bStart + k + 1, esc(b[h.bStart + k]));
      }
      return;
    }
    const la = h.aEnd - h.aStart; const lb = h.bEnd - h.bStart;
    for (let k = 0; k < Math.max(la, lb); k++) {
      const x = k < la ? a[h.aStart + k] : null; const y = k < lb ? b[h.bStart + k] : null;
      if (h.type === 'blank') { row('eq', x != null ? h.aStart + k + 1 : null, esc(x ?? ''), y != null ? h.bStart + k + 1 : null, esc(y ?? '')); continue; }
      if (x != null && y != null) {
        const seg = diffInline(x, y, { mode: inline, ignoreCase: opts.ignoreCase });
        const L = seg.filter((s) => s.type !== 'ins').map((s) => (s.type === 'del' ? `<del>${esc(s.text)}</del>` : esc(s.text))).join('');
        const R = seg.filter((s) => s.type !== 'del').map((s) => (s.type === 'ins' ? `<ins>${esc(s.text)}</ins>` : esc(s.text))).join('');
        row('mod', h.aStart + k + 1, L, h.bStart + k + 1, R);
      } else if (x != null) row('del', h.aStart + k + 1, esc(x), null, '');
      else row('add', null, '', h.bStart + k + 1, esc(y));
    }
  });
  return `<!doctype html><html><head><meta charset="utf-8"><title>Comparison: ${esc(aName)} vs ${esc(bName)}</title><style>
body{font:13px/1.45 system-ui,sans-serif;margin:20px;color:#222}h1{font-size:18px}table{border-collapse:collapse;width:100%;table-layout:fixed}
td{vertical-align:top;padding:1px 6px;font-family:Consolas,Menlo,monospace;white-space:pre-wrap;word-break:break-all}td.n{width:48px;color:#888;text-align:right}
tr.add td.t:last-child,tr.add td.n:nth-child(3){background:#e6ffec}tr.del td.t:nth-child(2),tr.del td.n:first-child{background:#ffebe9}
tr.mod td{background:#fff8e6}del{background:#ffc7c2;text-decoration:none}ins{background:#b4f0c0;text-decoration:none}tr.skip td{color:#888;background:#f4f4f4;font-style:italic}
.sum span{margin-right:16px}</style></head><body><h1>Comparison report</h1>
<p><b>Left:</b> ${esc(aName)}<br><b>Right:</b> ${esc(bName)}</p>
<p class="sum"><span>${st.changes} difference(s)</span><span>${st.added} added</span><span>${st.deleted} deleted</span><span>${st.modified} modified</span></p>
<table>${rows.join('\n')}</table><p style="color:#888">Generated by TextMason.</p></body></html>`;
}

/** Folder comparison of two listings Map(rel -> {size, hash}) (FR-DIFF-024/025). */
export function compareListings(left, right) {
  const out = [];
  for (const [rel, l] of left) {
    const r = right.get(rel);
    if (!r) out.push({ rel, status: 'leftOnly', left: l });
    else out.push({ rel, status: l.size === r.size && l.hash === r.hash ? 'same' : 'modified', left: l, right: r });
  }
  for (const [rel, r] of right) if (!left.has(rel)) out.push({ rel, status: 'rightOnly', right: r });
  return out.sort((x, y) => (x.rel < y.rel ? -1 : x.rel > y.rel ? 1 : 0));
}

/** Byte comparison accumulator (FR-DIFF-026). Call repeatedly with consecutive chunks. */
export function compareBytes(a, b, acc = { offset: 0, diffCount: 0, diffs: [], max: 1000 }) {
  const n = Math.min(a.length, b.length);
  for (let i = 0; i < n; i++) {
    if (a[i] !== b[i]) { acc.diffCount++; if (acc.diffs.length < acc.max) acc.diffs.push({ offset: acc.offset + i, a: a[i], b: b[i] }); }
  }
  acc.offset += n;
  return acc;
}
