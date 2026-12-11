// Compare: editor diff + table diff, folder and binary compare, change sets (FR-DIFF-001..030).
import { el, invoke, basename, fmtBytes, debounce, escapeHtml } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick, toast } from '../ui.mjs';
import { diffLines, diffStats, diffInline, htmlReport } from '/core/diff.mjs';
import { saveSettings } from './settings.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const PREF_DEFAULTS = { inline: false, ignoreWhitespace: false, ignoreCase: false, ignoreBlank: false, ignoreEol: true, collapse: false, context: 3, view: 'editor', granularity: 'word' };
export const prefs = () => { const p = { ...PREF_DEFAULTS }; for (const k of Object.keys(PREF_DEFAULTS)) if (state.settings['diff.' + k] !== undefined) p[k] = state.settings['diff.' + k]; return p; };
const setPref = (k, v) => saveSettings({ ['diff.' + k]: v });

const tempModel = (text, lang, tag) => monaco.editor.createModel(text, lang || 'plaintext', monaco.Uri.parse(`textmason-cmp:/${tag}/${Date.now()}-${Math.random().toString(36).slice(2, 7)}`));
/** Open a compare tab. Temp models listed in `owned` are disposed when the tab closes. */
export function openDiff({ title, left, right, leftName, rightName, owned = [] }) {
  const doc = new wb.Doc({ kind: 'diff', title, left, right, leftName: leftName || 'Left', rightName: rightName || 'Right', owned });
  wb.showDoc(doc.id); return doc;
}
emitter.on('doc:closed', (d) => {
  if (d.kind === 'diff') setTimeout(() => { for (const m of d.owned || []) if (!m.isDisposed() && ![...wb.docs.values()].some((o) => o.model === m || o.left === m || o.right === m)) m.dispose(); }, 0);
});

// ------------------------------------------------------------------ diff tab
const pools = new Map(); // per editor group (CR-U11)
function diffEditorFor(group) {
  let p = pools.get(group.id);
  if (!p) { p = { el: el('div', { style: { position: 'absolute', inset: 0 } }) }; p.editor = monaco.editor.createDiffEditor(p.el, { automaticLayout: true, originalEditable: false, renderOverviewRuler: true, diffAlgorithm: 'advanced' }); pools.set(group.id, p); }
  return p;
}
const chk = (label, value, onchange, title) => el('label', { class: 'check', style: { margin: 0 }, title: title || label }, el('input', { type: 'checkbox', checked: !!value, onchange: (e) => onchange(e.target.checked) }), label);

function mountDiff({ doc, group, host }) {
  const P = prefs(); if (P.ignoreCase || P.ignoreBlank) P.view = 'table';
  const bar1 = el('div', { class: 'ctoolbar' }); const bar2 = el('div', { class: 'ctoolbar', style: { flexWrap: 'wrap' } });
  const body = el('div', { class: 'diff-host' }); host.append(bar1, bar2, body);
  const counter = el('span', { class: 'muted small diff-counter' }); const eolNote = el('span', { class: 'warn small' });
  const pool = diffEditorFor(group); const diff = pool.editor; const tableHost = el('div', { class: 'diff-table-host' });
  let cur = -1; let changes = [];
  const subs = [];

  const applyEditorOpts = () => diff.updateOptions({ renderSideBySide: !P.inline, ignoreTrimWhitespace: P.ignoreWhitespace, hideUnchangedRegions: { enabled: P.collapse, contextLineCount: P.context, minimumLineCount: 3, revealLineCount: 20 }, fontSize: (state.settings['editor.fontSize'] || 14) + state.zoom, fontFamily: state.settings['editor.fontFamily'] });
  const eolCheck = () => { const a = doc.left.getEOL(); const b = doc.right.getEOL(); eolNote.textContent = a !== b && !P.ignoreEol ? ` Line endings differ: ${a === '\r\n' ? 'CRLF' : 'LF'} ↔ ${b === '\r\n' ? 'CRLF' : 'LF'}` : ''; };
  const setCounter = () => { counter.textContent = changes.length ? `${cur >= 0 ? cur + 1 : '–'} of ${changes.length} difference(s)` : 'No differences'; doc.diffCount = changes.length; };

  // ---- editor view
  function showEditor() {
    tableHost.remove(); body.append(pool.el); applyEditorOpts(); diff.setModel({ original: doc.left, modified: doc.right });
  }
  subs.push(diff.onDidUpdateDiff(() => { if (P.view !== 'editor') return; changes = (diff.getLineChanges() || []).map((c) => ({ line: c.modifiedStartLineNumber || 1, end: Math.max(c.modifiedEndLineNumber, c.modifiedStartLineNumber) })); syncCur(); setCounter(); }));
  subs.push(diff.getModifiedEditor().onDidChangeCursorPosition(() => { if (P.view === 'editor') { syncCur(); setCounter(); } }));
  function syncCur() { const ln = diff.getModifiedEditor().getPosition()?.lineNumber || 1; cur = changes.findIndex((c) => ln <= c.end); if (cur < 0 && changes.length && ln > changes[changes.length - 1].end) cur = changes.length - 1; }

  // ---- table view (all ignore options, word/char granularity)
  function renderTable() {
    const opts = { ignoreCase: P.ignoreCase, ignoreWhitespace: P.ignoreWhitespace, ignoreBlank: P.ignoreBlank, ignoreEol: P.ignoreEol };
    const { a, b, hunks } = diffLines(doc.left.getValue(), doc.right.getValue(), opts); const st = diffStats(hunks);
    const big = a.length + b.length > 40000; const collapse = P.collapse || big;
    const rows = []; changes = [];
    const tr = (cls, na, la, nb, lb, attrs = '') => rows.push(`<tr class="${cls}"${attrs}><td class="n">${na ?? ''}</td><td class="t">${la}</td><td class="n">${nb ?? ''}</td><td class="t">${lb}</td></tr>`);
    hunks.forEach((h, hi) => {
      if (h.type === 'equal') {
        const len = h.aEnd - h.aStart; const head = hi === 0 ? 0 : P.context; const tail = hi === hunks.length - 1 ? 0 : P.context;
        for (let k = 0; k < len; k++) {
          if (collapse && len > head + tail + 1 && k >= head && k < len - tail) { if (k === head) tr('skip', '', `⋯ ${len - head - tail} unchanged line(s)`, '', ''); continue; }
          tr('eq', h.aStart + k + 1, escapeHtml(a[h.aStart + k]), h.bStart + k + 1, escapeHtml(b[h.bStart + k]));
        }
        return;
      }
      const la = h.aEnd - h.aStart; const lb = h.bEnd - h.bStart;
      if (h.type === 'blank') { for (let k = 0; k < Math.max(la, lb); k++) tr('eq', k < la ? h.aStart + k + 1 : null, '', k < lb ? h.bStart + k + 1 : null, ''); return; }
      changes.push({ line: h.bStart + 1 }); const id = changes.length - 1;
      for (let k = 0; k < Math.max(la, lb); k++) {
        const x = k < la ? a[h.aStart + k] : null; const y = k < lb ? b[h.bStart + k] : null; const first = k === 0 ? ` data-change="${id}"` : '';
        if (x != null && y != null) {
          const seg = diffInline(x, y, { mode: P.granularity, ignoreCase: P.ignoreCase });
          tr('mod', h.aStart + k + 1, seg.filter((s) => s.type !== 'ins').map((s) => (s.type === 'del' ? `<del>${escapeHtml(s.text)}</del>` : escapeHtml(s.text))).join(''),
            h.bStart + k + 1, seg.filter((s) => s.type !== 'del').map((s) => (s.type === 'ins' ? `<ins>${escapeHtml(s.text)}</ins>` : escapeHtml(s.text))).join(''), first);
        } else if (x != null) tr('del', h.aStart + k + 1, escapeHtml(x), null, '', first); else tr('add', null, '', h.bStart + k + 1, escapeHtml(y), first);
      }
    });
    tableHost.innerHTML = `<div class="diff-sum muted small">${st.added} added · ${st.deleted} deleted · ${st.modified} modified${big && !P.collapse ? ' · unchanged sections collapsed (large files)' : ''}</div><table class="diff-table"><colgroup><col style="width:52px"><col><col style="width:52px"><col></colgroup><tr class="hdr"><th></th><th>${escapeHtml(doc.leftName)}</th><th></th><th>${escapeHtml(doc.rightName)}</th></tr>${rows.join('')}</table>`;
    cur = changes.length ? Math.min(Math.max(cur, 0), changes.length - 1) : -1; setCounter();
  }
  function showTable() { pool.el.remove(); diff.setModel(null); body.append(tableHost); renderTable(); }
  const liveTable = debounce(() => { if (P.view === 'table') renderTable(); }, 300);
  for (const m of [doc.left, doc.right]) subs.push(m.onDidChangeContent(() => { liveTable(); eolCheck(); }));

  const nav = (dir) => {
    if (!changes.length) return;
    if (P.view === 'editor') { diff.goToDiff(dir === 1 ? 'next' : 'previous'); return; }
    cur = (cur + dir + changes.length) % changes.length; setCounter();
    tableHost.querySelector(`[data-change="${cur}"]`)?.scrollIntoView({ block: 'center' });
    tableHost.querySelectorAll('tr.current').forEach((r) => r.classList.remove('current')); tableHost.querySelector(`[data-change="${cur}"]`)?.classList.add('current');
  };
  const show = () => { doc.nav = nav; if (P.view === 'table') showTable(); else showEditor(); viewSel.value = P.view; };
  const opt = (k, needsTable = false) => (v) => { P[k] = v; setPref(k, v); if (needsTable && v && P.view !== 'table') { P.view = 'table'; } show(); eolCheck(); };
  const viewSel = el('select', { class: 'input', title: 'View', onchange: (e) => { P.view = e.target.value; setPref('view', P.view); show(); } }, el('option', { value: 'editor' }, 'Editor view'), el('option', { value: 'table' }, 'Table view'));
  const granSel = el('select', { class: 'input', title: 'Highlight granularity (table view)', onchange: (e) => { P.granularity = e.target.value; setPref('granularity', P.granularity); if (P.view === 'table') renderTable(); } }, el('option', { value: 'word', selected: P.granularity === 'word' }, 'Word level'), el('option', { value: 'char', selected: P.granularity === 'char' }, 'Character level'));
  const ctx = el('input', { class: 'input', type: 'number', min: 0, max: 50, value: P.context, style: { width: '52px' }, title: 'Context lines around changes', onchange: (e) => { P.context = Math.max(0, Math.min(50, Number(e.target.value) || 0)); setPref('context', P.context); show(); } });

  bar1.append(el('strong', {}, 'Compare'), el('span', { class: 'muted' }, doc.title), counter, eolNote, el('span', { style: { flex: 1 } }),
    el('button', { class: 'btn small', title: 'Previous difference (Shift+F7)', onclick: () => nav(-1) }, '↑ Previous'), el('button', { class: 'btn small', title: 'Next difference (F7)', onclick: () => nav(1) }, '↓ Next'),
    el('button', { class: 'btn small', title: 'Swap left and right', onclick: () => { [doc.left, doc.right] = [doc.right, doc.left]; [doc.leftName, doc.rightName] = [doc.rightName, doc.leftName]; show(); eolCheck(); } }, '⇄ Swap'),
    el('button', { class: 'btn small', title: 'Refresh comparison', onclick: () => show() }, '⟳'),
    el('button', { class: 'btn small', title: 'Export comparison report (HTML)', onclick: () => exportReport(doc, P) }, 'Export…'));
  bar2.append(viewSel, granSel, chk('Inline', P.inline, opt('inline')), chk('Ignore whitespace', P.ignoreWhitespace, opt('ignoreWhitespace')),
    chk('Ignore case', P.ignoreCase, opt('ignoreCase', true), 'Ignore case (switches to table view)'), chk('Ignore blank lines', P.ignoreBlank, opt('ignoreBlank', true), 'Ignore blank lines (switches to table view)'),
    chk('Ignore line endings', P.ignoreEol, opt('ignoreEol')), chk('Collapse unchanged', P.collapse, opt('collapse')), el('label', { class: 'muted small' }, 'Context'), ctx);
  doc.nav = nav;
  show(); eolCheck(); setCounter();
  group.custom = { dispose() { liveTable.cancel(); subs.forEach((s) => s.dispose()); diff.setModel(null); pool.el.remove(); if (doc.nav === nav) doc.nav = null; }, refresh: show };
}

async function exportReport(doc, P) {
  const html = htmlReport(doc.leftName, doc.rightName, doc.left.getValue(), doc.right.getValue(), { ignoreCase: P.ignoreCase, ignoreWhitespace: P.ignoreWhitespace, ignoreBlank: P.ignoreBlank, ignoreEol: P.ignoreEol, context: P.collapse ? P.context : -1, inline: P.granularity });
  const p = await invoke('dialog:save', { defaultPath: 'comparison-report.html' }); if (!p) return null;
  await invoke('fs:write', p, html, { encoding: 'utf8', eol: 'LF' }); toast('Comparison report saved: ' + basename(p), 'info'); return p;
}

// ------------------------------------------------------------------ change set tab (folder compare, commit compare, replace preview)
const STATUS = { same: ['=', 'Identical'], modified: ['≠', 'Modified'], leftOnly: ['◀', 'Only in left (missing on right)'], rightOnly: ['▶', 'Only in right (missing on left)'], A: ['+', 'Added'], D: ['−', 'Deleted'], M: ['≠', 'Modified'], R: ['→', 'Renamed'], C: ['⧉', 'Copied'], T: ['≠', 'Type changed'] };
/** doc: {kind:'changeset', title, subtitle, entries:[{label, status, detail, open()}], actions:[{label, run(doc)}]} */
function mountChangeset({ doc, group, host }) {
  let hideSame = doc.hideSame ?? true;
  const list = el('div', { class: 'changeset' });
  const render = () => {
    list.innerHTML = '';
    const shown = doc.entries.filter((e) => !(hideSame && e.status === 'same'));
    if (!shown.length) list.append(el('div', { class: 'pad muted' }, doc.entries.length ? 'All files are identical.' : 'No differences.'));
    for (const e of shown) {
      const [sym, tip] = STATUS[e.status] || ['•', e.status];
      list.append(el('div', { class: `cs-row st-${e.status}`, tabindex: 0, title: tip, ondblclick: () => e.open?.(), onkeydown: (k) => { if (k.key === 'Enter' && k.target === k.currentTarget) e.open?.(); } },
        el('span', { class: 'cs-sym' }, sym), el('span', { class: 'cs-label' }, e.label), el('span', { class: 'muted small' }, e.detail || tip), e.open ? el('button', { class: 'btn small', onclick: () => e.open() }, 'Open') : null));
    }
  };
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, doc.heading || 'Changes'), el('span', { class: 'muted' }, doc.subtitle || ''), el('span', { style: { flex: 1 } }),
    doc.entries.some((e) => e.status === 'same') ? chk('Hide identical', hideSame, (v) => { hideSame = doc.hideSame = v; render(); }) : null,
    ...(doc.actions || []).map((a) => el('button', { class: 'btn small' + (a.primary ? ' primary' : ''), onclick: () => a.run(doc) }, a.label))), list);
  render();
  group.custom = { dispose() {}, refresh: render };
}
export function openChangeset(init) { const d = new wb.Doc({ kind: 'changeset', ...init }); wb.showDoc(d.id); return d; }

// ------------------------------------------------------------------ binary compare tab
function mountBinary({ doc, host, group }) {
  const r = doc.result; const hex = (n) => n.toString(16).toUpperCase().padStart(2, '0');
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'Binary compare'), el('span', { class: 'muted' }, `${basename(doc.leftPath)} ↔ ${basename(doc.rightPath)}`)),
    el('div', { class: 'pad' },
      el('p', {}, r.equal ? 'The files are byte-for-byte identical.' : `${r.diffCount.toLocaleString()} differing byte(s) in the common range${r.sizeA !== r.sizeB ? `; sizes differ by ${fmtBytes(Math.abs(r.sizeDifference))}` : ''}.`),
      el('p', { class: 'muted small' }, `Left: ${doc.leftPath} (${r.sizeA.toLocaleString()} bytes) · Right: ${doc.rightPath} (${r.sizeB.toLocaleString()} bytes)`),
      r.diffs.length ? el('table', { class: 'diff-table bin', html: `<tr class="hdr"><th>Offset</th><th>Left</th><th>Right</th></tr>${r.diffs.map((d) => `<tr><td class="n">0x${d.offset.toString(16).toUpperCase().padStart(8, '0')}</td><td>${hex(d.a)}</td><td>${hex(d.b)}</td></tr>`).join('')}${r.truncated ? `<tr class="skip"><td colspan="3">… first ${r.diffs.length} of ${r.diffCount} shown</td></tr>` : ''}` }) : null));
  group.custom = { dispose() {} };
}

// ------------------------------------------------------------------ commands
async function textOf(p) { const d = wb.allTextDocs().find((x) => x.path === p); if (d) return { model: d.model, name: d.displayName }; const t = await invoke('fs:readText', p); return t == null ? null : { model: tempModel(t, null, 'file'), name: basename(p), temp: true }; }
export async function compareFiles(a, b) {
  const A = await textOf(a); const B = await textOf(b);
  if (!A || !B) { for (const x of [A, B]) if (x?.temp) x.model.dispose(); return toast('Could not read one of the files.', 'err'); }
  return openDiff({ title: `${A.name} ↔ ${B.name}`, left: A.model, right: B.model, leftName: a, rightName: b, owned: [A, B].filter((x) => x.temp).map((x) => x.model) });
}
export async function compareFolders(left, right) {
  if (!left) [left] = await invoke('dialog:open', { folder: true }); if (!left) return null;
  if (!right) [right] = await invoke('dialog:open', { folder: true, defaultPath: left }); if (!right) return null;
  toast('Comparing folders…', 'info', { timeout: 1500 });
  let r; try { r = await invoke('fs:compareFolders', left, right); } catch (e) { return toast(e.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), 'err'); }
  const sep = window.textmason.platform === 'win32' ? '\\' : '/'; const at = (root, rel) => root + sep + rel.split('/').join(sep);
  const entries = r.entries.map((e) => ({ label: e.rel, status: e.status, detail: e.status === 'modified' ? `${fmtBytes(e.left.size)} → ${fmtBytes(e.right.size)}` : e.status === 'same' ? fmtBytes(e.left.size) : STATUS[e.status][1],
    open: e.status === 'modified' || e.status === 'same' ? () => compareAuto(at(left, e.rel), at(right, e.rel)) : () => wb.openAndShow(at(e.status === 'leftOnly' ? left : right, e.rel)) }));
  const c = r.counts;
  return openChangeset({ title: `${basename(left)} ↔ ${basename(right)}`, heading: 'Folder compare', subtitle: `${c.modified} modified · ${c.leftOnly} only left · ${c.rightOnly} only right · ${c.same} identical`, entries, counts: c,
    actions: [{ label: 'Refresh', run: (d) => { wb.closeDoc(d.id); compareFolders(left, right); } }] });
}
/** Text files open in the diff editor; binary files in the byte comparison. */
export async function compareAuto(a, b) {
  const [ha, hb] = await Promise.all([invoke('fs:read', a, {}), invoke('fs:read', b, {})]).catch(() => [{ binary: true }, { binary: true }]);
  if (ha.binary || hb.binary || ha.large || hb.large) return compareBinary(a, b);
  return compareFiles(a, b);
}
export async function compareBinary(a, b) {
  if (!a) [a] = await invoke('dialog:open', {}); if (!a) return null;
  if (!b) [b] = await invoke('dialog:open', {}); if (!b) return null;
  let result; try { result = await invoke('fs:compareBinary', a, b); } catch (e) { return toast(e.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), 'err'); }
  const d = new wb.Doc({ kind: 'bindiff', title: `${basename(a)} ↔ ${basename(b)} [binary]`, leftPath: a, rightPath: b, result }); wb.showDoc(d.id); return d;
}
async function compareWithSaved() {
  const d = wb.activeDoc(); if (!d?.path || d.kind !== 'text') return toast('Compare with saved needs a saved file.', 'err');
  const r = await invoke('fs:read', d.path, { encoding: d.encoding, force: true });
  const left = tempModel(r.text ?? '', d.language, 'disk');
  return openDiff({ title: `${basename(d.path)} (on disk) ↔ (editor)`, left, right: d.model, leftName: d.path + ' (on disk)', rightName: d.displayName + ' (editor)', owned: [left] });
}
async function compareWithClipboard() {
  const d = wb.activeDoc(); if (!d || d.kind !== 'text') return toast('Open a text document first.', 'err');
  const left = tempModel(await invoke('clipboard:read'), d.language, 'clip');
  return openDiff({ title: `Clipboard ↔ ${d.displayName}`, left, right: d.model, leftName: 'Clipboard', rightName: d.displayName, owned: [left] });
}
let pendingSel = null;
async function compareSelections() {
  const d = wb.activeDoc(); const ed = wb.activeEditor(); if (!d || d.kind !== 'text') return toast('Select text in a document first.', 'err');
  const sels = ed.getSelections().filter((s) => !s.isEmpty());
  const label = (s) => `${d.displayName}:${s.startLineNumber}-${s.endLineNumber}`;
  let A; let B;
  if (sels.length >= 2) { A = { text: d.model.getValueInRange(sels[0]), name: label(sels[0]) }; B = { text: d.model.getValueInRange(sels[1]), name: label(sels[1]) }; }
  else if (sels.length === 1 && pendingSel) { A = pendingSel; B = { text: d.model.getValueInRange(sels[0]), name: label(sels[0]) }; pendingSel = null; }
  else if (sels.length === 1) { pendingSel = { text: d.model.getValueInRange(sels[0]), name: label(sels[0]) }; return toast('First selection remembered. Select the second block and run Compare Selections again.', 'info'); }
  else return toast('Select one or two blocks of text (Alt+click adds a second selection).', 'err');
  const l = tempModel(A.text, d.language, 'sel'); const r = tempModel(B.text, d.language, 'sel');
  return openDiff({ title: `${A.name} ↔ ${B.name}`, left: l, right: r, leftName: A.name, rightName: B.name, owned: [l, r] });
}
async function compareTwo(args) {
  if (args?.left && args?.right) return compareAuto(args.left, args.right);
  const items = wb.allTextDocs().map((d) => ({ label: d.displayName, description: d.path || '', d }));
  const pick = async (placeholder, exclude) => { const x = await quickPick([...items.filter((i) => i.d !== exclude), { label: 'Browse for a file…', browse: true }], { placeholder }); if (!x) return null; if (!x.browse) return x.d; const [p] = await invoke('dialog:open', {}); return p ? wb.openPath(p) : null; };
  const left = await pick('First (left) document'); if (!left) return null;
  const right = await pick('Second (right) document', left); if (!right) return null;
  return openDiff({ title: `${left.displayName} ↔ ${right.displayName}`, left: left.model, right: right.model, leftName: left.path || left.displayName, rightName: right.path || right.displayName });
}

export function installCompare() {
  emitter.on('custom:mount', (ctx) => { const k = ctx.doc.kind; if (k === 'diff') mountDiff(ctx); else if (k === 'changeset') mountChangeset(ctx); else if (k === 'bindiff') mountBinary(ctx); });
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Compare' });
  R('compare.withSaved', 'Compare with Saved', compareWithSaved);
  R('compare.two', 'Compare Two Documents…', compareTwo);
  R('compare.withClipboard', 'Compare Clipboard with Document', compareWithClipboard);
  R('compare.selections', 'Compare Selections', compareSelections);
  R('compare.folders', 'Compare Folders…', (a) => compareFolders(a?.left, a?.right));
  R('compare.binary', 'Compare Binary Files…', (a) => compareBinary(a?.left, a?.right));
  R('compare.next', 'Next Difference', () => wb.activeDoc()?.nav?.(1));
  R('compare.prev', 'Previous Difference', () => wb.activeDoc()?.nav?.(-1));
  R('compare.export', 'Export Comparison Report…', () => { const d = wb.activeDoc(); if (d?.kind !== 'diff') return toast('Open a comparison first.', 'err'); return exportReport(d, prefs()); });
}
