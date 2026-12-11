// Two-way and three-way merge engine with decisions, undo and conflict-marker support (FR-MRG-001..022, NFR-018).
// Pure module: works on arrays of lines. The UI renders a MergeSession; it never edits text directly.
import { matchSequences, splitWithEol, lineKey } from './diff.mjs';

const DECISIONS = new Set(['left', 'right', 'both', 'bothRL', 'base', 'manual']);
const eqArr = (x, y) => x.length === y.length && x.every((v, i) => v === y[i]);

/**
 * Three-way merge (diff3). Returns chunks:
 *  {type:'stable'|'left'|'right'|'both'|'conflict', base:[], left:[], right:[]}
 *  'left'/'right' = only that side changed; 'both' = both made the same change; 'conflict' = overlapping different changes.
 */
export function merge3(base, left, right, opts = {}) {
  const k = (arr) => arr.map((l) => lineKey(l, '', opts));
  const kb = k(base);
  const mL = new Array(base.length).fill(-1); const mR = new Array(base.length).fill(-1);
  for (const [i, j] of matchSequences(kb, k(left))) mL[i] = j;
  for (const [i, j] of matchSequences(kb, k(right))) mR[i] = j;
  const chunks = []; let i = 0; let j = 0; let r = 0;
  for (;;) {
    const s = i;
    while (i < base.length && mL[i] === j && mR[i] === r) { i++; j++; r++; }
    if (i > s) chunks.push({ type: 'stable', base: base.slice(s, i), left: left.slice(j - (i - s), j), right: right.slice(r - (i - s), r) });
    if (i >= base.length && j >= left.length && r >= right.length) break;
    let i2 = i; while (i2 < base.length && !(mL[i2] >= 0 && mR[i2] >= 0)) i2++;
    const j2 = i2 < base.length ? mL[i2] : left.length; const r2 = i2 < base.length ? mR[i2] : right.length;
    const B = base.slice(i, i2); const L = left.slice(j, j2); const R = right.slice(r, r2);
    const kB = k(B); const lSame = eqArr(kB, k(L)); const rSame = eqArr(kB, k(R));
    let type;
    if (lSame && rSame) type = 'stable';
    else if (lSame) type = 'right';
    else if (rSame) type = 'left';
    else type = eqArr(k(L), k(R)) ? 'both' : 'conflict';
    chunks.push({ type, base: B, left: L, right: R });
    i = i2; j = j2; r = r2;
  }
  return chunks;
}

/** Two-way merge: every difference between left and right is a decision ('conflict' with an empty base). */
export function merge2(left, right, opts = {}) {
  const k = (arr) => arr.map((l) => lineKey(l, '', opts));
  const pairs = matchSequences(k(left), k(right));
  const chunks = []; let pl = 0; let pr = 0;
  const stable = (a, b) => { const last = chunks[chunks.length - 1]; if (last?.type === 'stable') { last.left.push(...a); last.right.push(...b); last.base.push(...a); } else chunks.push({ type: 'stable', base: [...a], left: [...a], right: [...b] }); };
  for (const [i, j] of [...pairs, [left.length, right.length]]) {
    if (i > pl || j > pr) chunks.push({ type: 'conflict', base: [], left: left.slice(pl, i), right: right.slice(pr, j), twoWay: true });
    if (i < left.length) stable([left[i]], [right[j]]);
    pl = i + 1; pr = j + 1;
  }
  return chunks;
}

export const MARK = { start: '<<<<<<<', base: '|||||||', sep: '=======', end: '>>>>>>>' };
const isMark = (l, m) => l === m || l.startsWith(m + ' ');
export const hasConflictMarkers = (text) => /^<{7}(?: .*)?$/m.test(text) && /^>{7}(?: .*)?$/m.test(text) && /^={7}$/m.test(text);

/** Parse Git-style conflict markers (merge and diff3 styles) into chunks. Throws on malformed blocks. */
export function parseConflictMarkers(text) {
  const lines = splitWithEol(text).lines; const chunks = []; let stable = [];
  const flush = () => { if (stable.length) chunks.push({ type: 'stable', base: stable, left: stable, right: stable }); stable = []; };
  for (let n = 0; n < lines.length; n++) {
    if (!isMark(lines[n], MARK.start)) { stable.push(lines[n]); continue; }
    flush(); const startLine = n + 1;
    const c = { type: 'conflict', base: [], left: [], right: [], leftLabel: lines[n].slice(8), rightLabel: '', hasBase: false };
    let part = 'left';
    for (n++; n < lines.length; n++) {
      const l = lines[n];
      if (part === 'left' && isMark(l, MARK.base)) { part = 'base'; c.hasBase = true; continue; }
      if ((part === 'left' || part === 'base') && l === MARK.sep) { part = 'right'; continue; }
      if (part === 'right' && isMark(l, MARK.end)) { c.rightLabel = l.slice(8); part = 'done'; break; }
      c[part].push(l);
    }
    if (part !== 'done') throw new Error(`Unterminated conflict block starting at line ${startLine}`);
    c.twoWay = !c.hasBase;
    chunks.push(c);
  }
  flush();
  return chunks;
}

/** Remove conflict markers keeping one side ('left'|'right'|'both'|'base'). */
export function stripConflictMarkers(text, keep = 'left') {
  if (!['left', 'right', 'both', 'base'].includes(keep)) throw new Error(`Invalid side: ${keep}`);
  const { eols } = splitWithEol(text); const eol = eols.find(Boolean) || '\n';
  const out = [];
  for (const c of parseConflictMarkers(text)) {
    if (c.type === 'stable') out.push(...c.left);
    else out.push(...(keep === 'both' ? [...c.left, ...c.right] : c[keep]));
  }
  return out.join(eol) + (/(\r\n|\r|\n)$/.test(text) ? eol : '');
}

/**
 * Interactive merge state. decisions: null | 'left' | 'right' | 'both' (left then right) | 'bothRL' | 'base' | 'manual'.
 */
export class MergeSession {
  constructor(chunks, { threeWay = true, autoMerge = true, labels = {}, eol = '\n', finalEol = false } = {}) {
    this.threeWay = threeWay; this.eol = eol; this.finalEol = finalEol; this.labels = { left: 'left', right: 'right', ...labels };
    this.chunks = chunks.map((c) => ({ ...c, decision: c.type === 'stable' ? 'left' : null, manual: null, auto: false }));
    this.undoStack = []; this.dirty = false;
    if (autoMerge) for (const c of this.chunks) if (c.type === 'left' || c.type === 'right' || c.type === 'both') { c.decision = c.type === 'right' ? 'right' : 'left'; c.auto = true; }
  }
  /** Chunks that need or had a decision (everything except stable). */
  changeIndexes() { return this.chunks.map((c, i) => (c.type === 'stable' ? -1 : i)).filter((i) => i >= 0); }
  conflictIndexes() { return this.chunks.map((c, i) => (c.type === 'conflict' ? i : -1)).filter((i) => i >= 0); }
  isUnresolved(c) { return c.type !== 'stable' && c.decision == null; }
  unresolvedCount() { return this.chunks.filter((c) => this.isUnresolved(c)).length; }
  linesOf(c) {
    switch (c.decision) {
      case 'left': return c.left;
      case 'right': return c.right;
      case 'both': return [...c.left, ...c.right];
      case 'bothRL': return [...c.right, ...c.left];
      case 'base': return c.base;
      case 'manual': return c.manual;
      default: return [`${MARK.start} ${this.labels.left}`, ...c.left, ...(this.threeWay && !c.twoWay ? [`${MARK.base} base`, ...c.base] : []), MARK.sep, ...c.right, `${MARK.end} ${this.labels.right}`];
    }
  }
  /** Result lines plus each chunk's [start, end) line range in the result. */
  layout() {
    const lines = []; const ranges = [];
    for (const c of this.chunks) { const s = lines.length; for (const l of this.linesOf(c)) lines.push(l); ranges.push([s, lines.length]); }
    return { lines, ranges };
  }
  /** Result text with the inputs' line ending and final newline (set by createMerge / fromConflictMarkers). */
  resultText(eol = this.eol) { const lines = this.layout().lines; return lines.join(eol) + (this.finalEol && lines.length ? eol : ''); }
  resolve(i, decision, manualLines = null) {
    const c = this.chunks[i]; if (!c || c.type === 'stable') return false;
    if (!DECISIONS.has(decision) || (decision === 'manual' && !Array.isArray(manualLines))) throw new Error(`Invalid merge decision: ${decision}`);
    this.undoStack.push({ i, decision: c.decision, manual: c.manual, auto: c.auto });
    c.decision = decision; c.manual = decision === 'manual' ? [...manualLines] : null; c.auto = false; this.dirty = true;
    return true;
  }
  /** Apply a decision to every change ('left' | 'right' | 'base'); one undo step. */
  resolveAll(decision, { onlyUnresolved = false } = {}) {
    if (!['left', 'right', 'both', 'base'].includes(decision)) throw new Error(`Invalid merge decision: ${decision}`);
    const batch = [];
    for (const i of this.changeIndexes()) {
      const c = this.chunks[i]; if (onlyUnresolved && c.decision != null) continue;
      batch.push({ i, decision: c.decision, manual: c.manual, auto: c.auto }); c.decision = decision; c.manual = null; c.auto = false;
    }
    if (batch.length) { this.undoStack.push({ batch }); this.dirty = true; }
    return batch.length;
  }
  undo() {
    const u = this.undoStack.pop(); if (!u) return false;
    for (const s of u.batch || [u]) Object.assign(this.chunks[s.i], { decision: s.decision, manual: s.manual, auto: s.auto });
    this.dirty = true;
    return true;
  }
  next(from, list = this.conflictIndexes()) { return list.find((i) => i > from) ?? list[0] ?? -1; }
  prev(from, list = this.conflictIndexes()) { return [...list].reverse().find((i) => i < from) ?? list[list.length - 1] ?? -1; }
  /** Completion guard (NFR-018 / AT-035). */
  canSave() {
    if (this.unresolvedCount()) return { ok: false, reason: `${this.unresolvedCount()} unresolved conflict(s)` };
    const marker = this.layout().lines.findIndex((l) => isMark(l, MARK.start) || isMark(l, MARK.end));
    if (marker >= 0) return { ok: false, reason: `Conflict marker left on result line ${marker + 1}` };
    return { ok: true };
  }
  summary() {
    const s = { stable: 0, autoMerged: 0, conflicts: 0, unresolved: 0, left: 0, right: 0, both: 0, base: 0, manual: 0 };
    for (const c of this.chunks) {
      if (c.type === 'stable') { s.stable++; continue; }
      if (c.type === 'conflict') s.conflicts++;
      if (c.auto) s.autoMerged++;
      else if (c.decision == null) s.unresolved++;
      else s[c.decision === 'bothRL' ? 'both' : c.decision]++;
    }
    return s;
  }
}

/** Build a session from texts. base === null selects two-way merge. */
export function createMerge(baseText, leftText, rightText, opts = {}) {
  const Ls = splitWithEol(leftText); const L = Ls.lines; const R = splitWithEol(rightText).lines;
  const fmt = { eol: dominantEol(Ls.eols), finalEol: Boolean(Ls.eols[Ls.eols.length - 1]) };
  if (baseText == null) return new MergeSession(merge2(L, R, opts), { ...opts, ...fmt, threeWay: false });
  return new MergeSession(merge3(splitWithEol(baseText).lines, L, R, opts), { ...opts, ...fmt, threeWay: true });
}
/** Session for a document containing conflict markers; keeps its line ending and final newline. */
export function fromConflictMarkers(text, opts = {}) {
  const chunks = parseConflictMarkers(text); const { eols } = splitWithEol(text);
  return new MergeSession(chunks, { autoMerge: false, ...opts, threeWay: chunks.some((c) => c.hasBase), eol: dominantEol(eols), finalEol: Boolean(eols[eols.length - 1]) });
}
function dominantEol(eols) { const n = { '\r\n': 0, '\n': 0, '\r': 0 }; for (const e of eols) if (e) n[e]++; return n['\r\n'] > n['\n'] && n['\r\n'] >= n['\r'] ? '\r\n' : n['\r'] > n['\n'] ? '\r' : '\n'; }
