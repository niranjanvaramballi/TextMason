// Merge view: two-way and three-way merge with conflict resolution (FR-MRG-001..022, NFR-018, AT-027..035).
// The MergeSession (src/core/merge.mjs) owns all decisions; this module renders it and writes the result.
import { el, invoke, basename, samePath } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { ask, toast, formDialog, infoDialog, quickPick } from '../ui.mjs';
import { createMerge, fromConflictMarkers, stripConflictMarkers, hasConflictMarkers } from '/core/merge.mjs';
import { openDiff } from './compare.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const mergeOpts = () => ({ autoMerge: state.settings['merge.autoMergeNonConflicting'] !== false, ignoreWhitespace: !!state.settings['merge.ignoreWhitespace'] });
const active = () => { const d = wb.activeDoc(); return d?.kind === 'merge' ? d : null; };

/** Open a merge tab. texts: {base|null, left, right}; out: path the result is saved to (optional). */
export function openMerge({ base = null, left, right, labels = {}, out = null, defaultOut = null, title, session = null, onSaved = null, lang = null, source = null }) {
  const s = session || createMerge(base, left, right, { ...mergeOpts(), labels: { left: labels.left || 'left', right: labels.right || 'right' } });
  // source: {doc, version} of an open document the result will replace; saving checks it was not edited meanwhile
  const doc = new wb.Doc({ kind: 'merge', title: title || `Merge: ${labels.left || 'left'} ↔ ${labels.right || 'right'}`, session: s, texts: { base, left, right }, labels, outPath: out, defaultOut, lang, onSaved, source, views: new Set() });
  doc.save = (o) => saveMerge(doc, o);
  doc.cur = s.next(-1, s.conflictIndexes().length ? s.conflictIndexes() : s.changeIndexes());
  wb.showDoc(doc.id); return doc;
}

const DECO = { left: 'mg-left', right: 'mg-right', both: 'mg-both', conflict: 'mg-conflict' };
function mountMerge({ doc, group, host }) {
  const s = doc.session; const three = s.threeWay;
  const status = el('span', { class: 'muted small mg-status' });
  const B = (label, title, fn, cls = '') => el('button', { class: 'btn small ' + cls, title, onclick: fn }, label);
  const bar1 = el('div', { class: 'ctoolbar' }, el('strong', {}, three ? 'Three-way merge' : 'Two-way merge'), el('span', { class: 'muted' }, doc.title), status, el('span', { style: { flex: 1 } }),
    B('◀ Conflict', 'Previous conflict', () => go('prev', 'conflict')), B('Conflict ▶', 'Next conflict', () => go('next', 'conflict')),
    B('◀ Change', 'Previous change', () => go('prev', 'change')), B('Change ▶', 'Next change', () => go('next', 'change')));
  const bar2 = el('div', { class: 'ctoolbar', style: { flexWrap: 'wrap' } },
    B('Accept Left', 'Use the left side for this block', () => decide('left')), B('Accept Right', 'Use the right side for this block', () => decide('right')),
    B('Both (L+R)', 'Keep left then right', () => decide('both')), B('Both (R+L)', 'Keep right then left', () => decide('bothRL')),
    B(three ? 'Reject (base)' : 'Reject (left)', 'Reject this change', () => decide('base')), B('Edit…', 'Edit this block by hand', () => editBlock()),
    el('span', { class: 'sep' }),
    B('All Left', 'Accept every change from the left', () => all('left')), B('All Right', 'Accept every change from the right', () => all('right')), B('Reject All', 'Reject every change', () => all('base')),
    el('span', { class: 'sep' }),
    B('Undo', 'Undo the last merge decision', () => { if (s.undo()) refreshAll(); else toast('Nothing to undo.', 'info'); }), B('Summary', 'Merge summary report', () => summary()), B('Preview', 'Compare the result with the left side', () => preview()),
    el('span', { style: { flex: 1 } }), B('Save Result', 'Save the merged output', () => saveMerge(doc), 'primary'));
  const panes = el('div', { class: 'mg-panes' + (three ? ' three' : '') }); const resultBox = el('div', { class: 'mg-result' });
  host.append(bar1, bar2, el('div', { class: 'mg-body' }, panes, el('div', { class: 'mg-label' }, 'Result (read-only — use the buttons or Edit… to change a block)'), resultBox));

  const lang = doc.lang || 'plaintext';
  doc.models ||= {
    left: monaco.editor.createModel(doc.texts.left ?? '', lang), right: monaco.editor.createModel(doc.texts.right ?? '', lang),
    base: three ? monaco.editor.createModel(doc.texts.base ?? s.chunks.flatMap((c) => c.base).join('\n'), lang) : null, result: monaco.editor.createModel('', lang),
  };
  const opts = { readOnly: true, automaticLayout: true, minimap: { enabled: false }, glyphMargin: false, folding: false, lineNumbersMinChars: 3, scrollBeyondLastLine: false, fontSize: (state.settings['editor.fontSize'] || 14) + state.zoom, fontFamily: state.settings['editor.fontFamily'] };
  const mk = (title, model) => { const box = el('div', { class: 'mg-pane' }, el('div', { class: 'mg-label' }, title)); const h = el('div', { class: 'mg-ed' }); box.append(h); panes.append(box); return monaco.editor.create(h, { ...opts, model }); };
  const eds = { left: mk(`Left — ${doc.labels.left || 'left'}`, doc.models.left) };
  if (three) eds.base = mk('Base (common ancestor)', doc.models.base);
  eds.right = mk(`Right — ${doc.labels.right || 'right'}`, doc.models.right);
  eds.result = monaco.editor.create(resultBox, { ...opts, model: doc.models.result });
  const decos = Object.fromEntries(Object.entries(eds).map(([k, e]) => [k, e.createDecorationsCollection()]));

  // source line ranges per chunk
  const src = { left: [], right: [], base: [] }; { const pos = { left: 0, right: 0, base: 0 }; for (const c of s.chunks) for (const k of ['left', 'right', 'base']) { src[k].push([pos[k], pos[k] + c[k].length]); pos[k] += c[k].length; } }
  const range = (r) => new monaco.Range(r[0] + 1, 1, Math.max(r[0] + 1, r[1]), 1);
  const decoFor = (i, c, r, extra = '') => ({ range: range(r), options: { isWholeLine: true, className: `${DECO[c.type] || ''} ${s.isUnresolved(c) ? 'mg-unresolved' : 'mg-resolved'} ${i === doc.cur ? 'mg-current' : ''} ${extra}`, overviewRuler: { color: c.type === 'conflict' ? (s.isUnresolved(c) ? '#e5484d' : '#30a46c') : '#3e63dd', position: monaco.editor.OverviewRulerLane.Full } } });

  function refresh({ reveal = true } = {}) {
    const { lines, ranges } = s.layout();
    doc.models.result.setValue(lines.join('\n'));
    const changes = s.changeIndexes();
    for (const k of Object.keys(eds)) {
      const list = [];
      for (const i of changes) { const c = s.chunks[i]; const r = k === 'result' ? ranges[i] : src[k][i]; if (r[1] > r[0] || i === doc.cur) list.push(decoFor(i, c, r[1] > r[0] ? r : [r[0], r[0] + 1], r[1] > r[0] ? '' : 'mg-empty')); }
      decos[k].set(list);
    }
    const conf = s.conflictIndexes(); const ci = conf.indexOf(doc.cur); const sum = s.summary();
    status.textContent = ` ${conf.length ? `Conflict ${ci >= 0 ? ci + 1 : '–'} of ${conf.length}` : 'No conflicts'} · ${s.unresolvedCount()} unresolved · ${sum.autoMerged} auto-merged`;
    status.classList.toggle('err', s.unresolvedCount() > 0);
    if (reveal && doc.cur >= 0) { for (const k of Object.keys(eds)) { const r = k === 'result' ? ranges[doc.cur] : src[k][doc.cur]; eds[k].revealLineInCenterIfOutsideViewport(r[0] + 1); } }
    emitter.emit('doc:dirty', doc);
  }
  const refreshAll = () => { for (const v of doc.views) v.refresh({ reveal: v === view }); };
  function go(dir, what) {
    const list = what === 'conflict' ? s.conflictIndexes() : s.changeIndexes();
    if (!list.length) return toast(what === 'conflict' ? 'There are no conflicts.' : 'There are no changes.', 'info');
    doc.cur = dir === 'next' ? s.next(doc.cur, list) : s.prev(doc.cur, list); refreshAll();
  }
  const needCur = () => { if (doc.cur < 0 || s.chunks[doc.cur]?.type === 'stable') { toast('Go to a change or conflict first (◀ ▶).', 'info'); return false; } return true; };
  function decide(decision) {
    if (!needCur()) return;
    s.resolve(doc.cur, decision);
    const nextUnresolved = s.changeIndexes().find((i) => i > doc.cur && s.isUnresolved(s.chunks[i]));
    if (nextUnresolved != null) doc.cur = nextUnresolved;
    refreshAll();
  }
  async function editBlock() {
    if (!needCur()) return;
    const c = s.chunks[doc.cur]; const r = await formDialog('Edit merged block', [{ id: 'text', label: 'Text for this block in the result', type: 'textarea', rows: 12, value: s.linesOf(c).join('\n') }], { okLabel: 'Use this text' });
    if (r == null) return;
    s.resolve(doc.cur, 'manual', r.text === '' ? [] : r.text.split(/\r\n|\r|\n/)); refreshAll();
    if (hasConflictMarkers(r.text)) toast('The block still contains conflict markers; it must be cleaned up before saving.', 'err');
  }
  function all(decision) { const n = s.resolveAll(decision); if (!n) return toast('There are no changes.', 'info'); refreshAll(); toast(`${n} block(s) set. Undo reverts this in one step.`, 'info'); }
  function summary() {
    const m = s.summary();
    infoDialog('Merge summary', [`Mode: ${three ? 'three-way' : 'two-way'}`, `Change blocks: ${s.changeIndexes().length} (conflicts: ${m.conflicts})`, `Auto-merged (non-conflicting): ${m.autoMerged}`,
      `Resolved — left: ${m.left}, right: ${m.right}, both: ${m.both}, rejected: ${m.base}, edited by hand: ${m.manual}`, `Unresolved: ${m.unresolved}`, `Result: ${s.layout().lines.length} line(s)`, `Output: ${doc.outPath || '(not chosen yet)'}`].join('\n'), { mono: true });
  }
  function preview() {
    const l = monaco.editor.createModel(doc.texts.left ?? '', lang); const r = monaco.editor.createModel(s.resultText('\n'), lang);
    openDiff({ title: `Merge preview: left ↔ result`, left: l, right: r, leftName: 'Left', rightName: 'Merged result', owned: [l, r] });
  }
  const view = { refresh, actions: { decide, go, all, editBlock, summary, preview, refresh: refreshAll } };
  doc.views.add(view); doc.actions = view.actions;
  refresh();
  group.custom = { dispose() { for (const e of Object.values(eds)) e.dispose(); doc.views.delete(view); if (doc.actions === view.actions) doc.actions = [...doc.views].pop()?.actions ?? null; }, refresh };
}
emitter.on('doc:closed', (d) => { if (d.kind === 'merge' && d.models) setTimeout(() => Object.values(d.models).forEach((m) => m && !m.isDisposed() && m.dispose()), 0); });

/** Save guard: never completes with unresolved conflicts or leftover markers (NFR-018, AT-035). */
export async function saveMerge(doc, { saveAs = false } = {}) {
  const s = doc.session; const g = s.canSave();
  if (!g.ok) { await ask(`The merge cannot be saved yet: ${g.reason}.`, ['OK'], { type: 'warning', detail: 'Resolve every conflict (Accept, Reject or Edit) before saving.' }); return false; }
  const p = (!saveAs && doc.outPath) || (await invoke('dialog:save', { defaultPath: doc.outPath || doc.defaultOut || 'merged.txt' })); if (!p) return false;
  const open = wb.allTextDocs().find((d) => samePath(d.path, p));
  if (open) {
    const edited = doc.source?.doc === open ? open.model.getAlternativeVersionId() !== doc.source.version : open.dirty;
    if (edited && (await ask(`${basename(p)} has unsaved changes made after the merge started. Replace them with the merge result?`, ['Replace', 'Cancel'], { type: 'warning' })) !== 0) return false;
    open.model.pushStackElement(); open.model.pushEditOperations([], [{ range: open.model.getFullModelRange(), text: s.resultText('\n') }], () => null); open.model.pushStackElement();
    if (!(await wb.saveDoc(open))) return false;
  } else {
    const prev = await invoke('fs:read', p, {}).catch(() => null); // keep the target's encoding and BOM when overwriting
    const r = await invoke('fs:write', p, s.resultText(), { encoding: prev?.text != null ? prev.encoding : 'utf8', bom: prev?.bom ?? false });
    if (!r.ok) { toast(`Save failed: ${r.message || r.error}`, 'err'); return false; }
  }
  doc.outPath = p; s.dirty = false; emitter.emit('doc:dirty', doc);
  toast(`Merged result saved to ${basename(p)}.`, 'info');
  await doc.onSaved?.(p);
  return true;
}

// ------------------------------------------------------------------ commands
async function pickPath(placeholder) {
  const items = wb.allTextDocs().filter((d) => d.path).map((d) => ({ label: d.displayName, description: d.path, p: d.path }));
  const x = await quickPick([...items, { label: 'Browse for a file…', browse: true }], { placeholder }); if (!x) return null;
  if (!x.browse) return x.p; const [p] = await invoke('dialog:open', {}); return p || null;
}
const read = async (p) => { const d = wb.allTextDocs().find((x) => samePath(x.path, p)); if (d) return d.model.getValue(); const t = await invoke('fs:readText', p); if (t == null) throw new Error(`Cannot read ${p}`); return t; };
const langOf = (p) => wb.allTextDocs().find((x) => samePath(x.path, p))?.language || null;

async function mergeFiles(a, three) {
  const base = three ? (a?.base || (await pickPath('Base (common ancestor) file'))) : null; if (three && !base) return null;
  const left = a?.left || (await pickPath('Left file (yours)')); if (!left) return null;
  const right = a?.right || (await pickPath('Right file (theirs)')); if (!right) return null;
  // the result goes where the user chooses on first save (never silently over the left file)
  return openMerge({ base: three ? await read(base) : null, left: await read(left), right: await read(right), labels: { left: basename(left), right: basename(right) }, out: a?.out ?? null, defaultOut: left, title: `${basename(left)} ⇄ ${basename(right)}`, lang: langOf(left) });
}
/** Open the active document's Git conflict markers in the merge view; the result replaces the document. */
export async function resolveMarkers(doc = wb.activeDoc(), { onSaved = null } = {}) {
  if (!doc || doc.kind !== 'text') return toast('Open a document with conflict markers.', 'err');
  const text = doc.model.getValue(); if (!hasConflictMarkers(text)) return toast('No conflict markers found in this document.', 'info');
  let session; try { session = fromConflictMarkers(text); } catch (e) { return toast(e.message, 'err'); }
  const c0 = session.chunks.find((c) => c.type === 'conflict'); session.labels = { left: c0.leftLabel || 'ours', right: c0.rightLabel || 'theirs' };
  const side = (k) => session.chunks.flatMap((c) => c[k]).join('\n');
  return openMerge({ session, base: session.threeWay ? side('base') : null, left: side('left'), right: side('right'), labels: session.labels, out: doc.path, title: `Conflicts: ${doc.displayName}`, lang: doc.language, onSaved, source: { doc, version: doc.model.getAlternativeVersionId() } });
}
async function stripMarkers() {
  const d = wb.activeDoc(); if (!d || d.kind !== 'text') return;
  const text = d.model.getValue(); if (!hasConflictMarkers(text)) return toast('No conflict markers found in this document.', 'info');
  const pick = await quickPick([{ label: 'Keep ours (first side)', k: 'left' }, { label: 'Keep theirs (second side)', k: 'right' }, { label: 'Keep both', k: 'both' }, { label: 'Keep base (diff3 style only)', k: 'base' }], { placeholder: 'Remove all conflict markers, keeping…' });
  if (!pick) return;
  let out; try { out = stripConflictMarkers(text, pick.k); } catch (e) { return toast(e.message, 'err'); }
  d.model.pushStackElement(); d.model.pushEditOperations([], [{ range: d.model.getFullModelRange(), text: out }], () => null); d.model.pushStackElement();
  toast('Conflict markers removed. Undo (Ctrl+Z) restores them.', 'info');
}

export function installMerge() {
  emitter.on('custom:mount', (ctx) => { if (ctx.doc.kind === 'merge') mountMerge(ctx); });
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Merge' });
  const A = (fn) => () => { const d = active(); if (!d?.actions) return toast('Open a merge first.', 'err'); return fn(d.actions); };
  R('merge.twoWay', 'Merge Two Files…', (a) => mergeFiles(a, false));
  R('merge.threeWay', 'Merge Three Files (with Base)…', (a) => mergeFiles(a, true));
  R('merge.resolveMarkers', 'Resolve Conflict Markers in Merge View', () => resolveMarkers());
  R('merge.stripMarkers', 'Remove Conflict Markers…', stripMarkers);
  R('merge.acceptLeft', 'Merge: Accept Left', A((x) => x.decide('left')));
  R('merge.acceptRight', 'Merge: Accept Right', A((x) => x.decide('right')));
  R('merge.acceptBoth', 'Merge: Accept Both', A((x) => x.decide('both')));
  R('merge.reject', 'Merge: Reject Change', A((x) => x.decide('base')));
  R('merge.edit', 'Merge: Edit Block…', A((x) => x.editBlock()));
  R('merge.nextConflict', 'Merge: Next Conflict', A((x) => x.go('next', 'conflict')));
  R('merge.prevConflict', 'Merge: Previous Conflict', A((x) => x.go('prev', 'conflict')));
  R('merge.nextChange', 'Merge: Next Change', A((x) => x.go('next', 'change')));
  R('merge.prevChange', 'Merge: Previous Change', A((x) => x.go('prev', 'change')));
  R('merge.acceptAllLeft', 'Merge: Accept All Left', A((x) => x.all('left')));
  R('merge.acceptAllRight', 'Merge: Accept All Right', A((x) => x.all('right')));
  R('merge.rejectAll', 'Merge: Reject All', A((x) => x.all('base')));
  R('merge.undo', 'Merge: Undo Decision', () => { const d = active(); if (d?.session.undo()) d.actions?.refresh(); });
  R('merge.summary', 'Merge: Summary Report', A((x) => x.summary()));
  R('merge.save', 'Merge: Save Result', () => { const d = active(); return d ? saveMerge(d) : toast('Open a merge first.', 'err'); });
}
