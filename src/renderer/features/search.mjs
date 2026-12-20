// Search view: find/replace in document, open documents, or folder (FR-S01..S06, FR-S09).
import { el, invoke, on, basename, relPath } from '../util.mjs';
import { unescapeExtended, expandReplacement, replaceAllText } from '/core/textTools.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { toast, ask } from '../ui.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { results, addResultFile, showPanel, openAt } from './panel.mjs';
import { setBookmarks, bookmarkedLines } from './bookmarks.mjs';
import * as wb from '../workbench.mjs';
import { openChangeset, openDiff } from './compare.mjs';
import { saveSettings } from './settings.mjs';
/* global monaco */

const S = { find: '', replace: '', matchCase: false, wholeWord: false, isRegex: false, extended: false, scope: 'folder', folder: '', include: '', exclude: '', inSelection: false };
let history = { find: [], replace: [], include: [], folder: [] };
let currentSearch = null;

function buildRegex(q = S, flags = 'g') {
  let src = q.isRegex ? q.find : (q.extended ? unescapeExtended(q.find) : q.find).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  if (q.wholeWord) src = `(?<![\\p{L}\\p{N}_])(?:${src})(?![\\p{L}\\p{N}_])`;
  return new RegExp(src, flags + 'u' + (q.matchCase ? '' : 'i') + (q.isRegex ? 'm' : ''));
}
const replOpts = (q = S) => ({ regex: q.isRegex, extended: q.extended });
async function remember(kind, value) { if (!value) return; history[kind] = [value, ...history[kind].filter((v) => v !== value)].slice(0, 25); await invoke('store:set', 'history', history); }

// ---- document-level operations
function docMatches(doc, q = S, range = null) {
  const m = doc.model; let re; try { re = buildRegex(q); } catch (e) { toast('Invalid regular expression: ' + e.message, 'err'); return null; }
  const text = range ? m.getValueInRange(range) : m.getValue(); const base = range ? m.getOffsetAt(range.getStartPosition()) : 0;
  const out = []; let x; re.lastIndex = 0;
  while ((x = re.exec(text))) { out.push({ start: base + x.index, end: base + x.index + x[0].length, text: x[0], m: x }); if (!x[0].length) re.lastIndex++; if (out.length > 200000) break; }
  return out;
}
function findAllInDocs(list) {
  results.clear(); showPanel('results'); let total = 0;
  for (const d of list) {
    const ed = wb.activeEditor(); const range = S.inSelection && d === wb.activeDoc() && !ed.getSelection().isEmpty() ? ed.getSelection() : null;
    const ms = docMatches(d, S, range); if (!ms) return; if (!ms.length) continue; total += ms.length;
    const m = d.model;
    addResultFile(d.path || d.title, ms.slice(0, 5000).map((x) => { const p = m.getPositionAt(x.start); const line = m.getLineContent(p.lineNumber); return { line: p.lineNumber, column: p.column, length: x.end - x.start, text: line.length > 400 ? line.slice(Math.max(0, p.column - 100), p.column + 300) : line, offsetInText: line.length > 400 ? Math.min(99, p.column - 1) : p.column - 1 }; }), { onClick: (hit) => { const gi = wb.groups.findIndex((g) => g.tabs.includes(d.id)); wb.showDoc(d.id, gi >= 0 ? gi : undefined, { selection: new monaco.Range(hit.line, hit.column, hit.line, hit.column + hit.length) }); } });
  }
  results.el.prepend(el('div', { class: 'output-line meta' }, `${total} match(es) for “${S.find}” in ${list.length} document(s)`));
}
function replaceAllInDoc(d) {
  const ed = wb.activeEditor(); const range = S.inSelection && d === wb.activeDoc() && !ed.getSelection().isEmpty() ? ed.getSelection() : null;
  const ms = docMatches(d, S, range); if (!ms || !ms.length) return 0;
  const m = d.model; const edits = ms.map((x) => ({ range: monaco.Range.fromPositions(m.getPositionAt(x.start), m.getPositionAt(x.end)), text: expandReplacement(S.replace, x.m, replOpts()) }));
  m.pushStackElement(); m.pushEditOperations([], edits, () => null); m.pushStackElement();
  return ms.length;
}

// ---- folder search via indexer (streaming)
function startFolderSearch() {
  if (currentSearch) invoke('search:cancel', currentSearch);
  const folder = S.folder || state.folder; if (!folder) return toast('Open a folder or enter a folder to search.', 'err');
  results.clear(); showPanel('results');
  const status = el('div', { class: 'output-line meta' }, `Searching “${S.find}” in ${folder}…`); results.el.append(status);
  const splitGlobs = (s) => s.split(/[,;]/).map((x) => x.trim()).filter(Boolean);
  const q = { query: S.isRegex ? S.find : S.extended ? unescapeExtended(S.find).replace(/[.*+?^${}()|[\]\\]/g, '\\$&') : S.find, isRegex: S.isRegex || S.extended, matchCase: S.matchCase, wholeWord: S.wholeWord, folders: folder.split(';').map((f) => f.trim()).filter(Boolean), include: splitGlobs(S.include), excludeGlobs: splitGlobs(S.exclude) };
  return new Promise(async (resolve) => {
    let count = 0; const all = [];
    // Listen before starting: a small search can finish before invoke() returns its id.
    let id = null; const early = [];
    const off = on('search:event', (m) => { if (id === null) early.push(m); else handle(m); });
    const handle = (m) => {
      if (m.id !== id) return;
      if (m.type === 'batch') for (const r of m.results) { count += r.matches.length; all.push(r); addResultFile(r.file, r.matches, { root: folder }); status.textContent = `Searching… ${count} match(es)`; }
      if (m.type === 'done' || m.type === 'error') { off(); currentSearch = null; status.textContent = m.type === 'error' ? 'Search failed: ' + m.message : `${m.count} match(es) in ${all.length} file(s) · ${m.files} file(s) searched${m.truncated ? ' · result limit reached' : ''}${m.cancelled ? ' · cancelled' : ''}`; resolve(all); }
    };
    currentSearch = id = await invoke('search:start', q);
    early.splice(0).forEach(handle);
  });
}
async function replaceInFolder() {
  const hits = await startFolderSearch(); if (!hits || !hits.length) return;
  const total = hits.reduce((a, r) => a + r.matches.length, 0);
  if ((await ask(`Replace ${total} occurrence(s) in ${hits.length} file(s) with “${S.replace}”?`, ['Replace All', 'Cancel'], { type: 'warning', detail: 'Open files are changed as undoable edits. Closed files are saved with their original encoding and line endings; the previous version of each file is kept in the Backups folder.' })) !== 0) return;
  let changed = 0, failed = 0;
  for (const r of hits) {
    const open = wb.findDocByPath(r.file);
    if (open && open.kind === 'text') { changed += replaceAllInDoc(open) ? 1 : 0; continue; }
    try {
      const f = await invoke('fs:read', r.file, {}); if (f.text == null || !f.lossless) { failed++; continue; }
      const out = replaceAllText(f.text, buildRegex(), S.replace, replOpts()).text;
      if (out !== f.text) { const w = await invoke('fs:write', r.file, out, { encoding: f.encoding, eol: f.mixedEol ? null : f.eol }); w.ok ? changed++ : failed++; }
    } catch { failed++; }
  }
  toast(`Replaced in ${changed} file(s)${failed ? `, ${failed} skipped (read-only, lossy encoding or write error)` : ''}`, failed ? 'err' : 'ok', { timeout: 6000 });
}

// ---- replace preview (FR-SRCH-020, AT-015): Apply writes exactly the previewed text, nothing else
async function previewReplace() {
  if (S.inSelection && S.scope === 'document') return toast('Preview works on whole documents. Turn off "In selection only" to preview.', 'info');
  let re; try { re = buildRegex(); } catch (e) { return toast('Invalid regular expression: ' + e.message, 'err'); }
  const items = []; let skipped = 0;
  if (S.scope === 'folder') {
    const hits = await startFolderSearch(); if (!hits?.length) return toast('No matches to replace.', 'info');
    if (hits.length > 2000) return toast(`${hits.length} files match. Narrow the search (include/exclude filters) to preview.`, 'err');
    for (const r of hits) {
      const open = wb.findDocByPath(r.file);
      if (open?.kind === 'text') { if (open.readOnly) { skipped++; continue; } items.push({ name: r.file, text: open.model.getValue(), lang: open.language, doc: open, version: open.model.getAlternativeVersionId() }); continue; }
      const f = await invoke('fs:read', r.file, {}).catch(() => null);
      if (f?.text == null || !f.lossless) { skipped++; continue; }
      items.push({ name: r.file, text: f.text, file: f });
    }
  } else {
    for (const d of S.scope === 'document' ? [wb.activeDoc()].filter((x) => x?.kind === 'text') : wb.allTextDocs()) {
      if (d.readOnly) { skipped++; continue; }
      items.push({ name: d.path || d.displayName, text: d.model.getValue(), lang: d.language, doc: d, version: d.model.getAlternativeVersionId() });
    }
  }
  const changes = [];
  for (const it of items) { const r = replaceAllText(it.text, re, S.replace, replOpts()); if (r.count) changes.push({ ...it, next: r.text, count: r.count }); }
  if (!changes.length) return toast('No matches to replace.', 'info');
  const total = changes.reduce((n, c) => n + c.count, 0);
  const entries = changes.map((c) => ({ label: relPath(state.folder, c.name) || c.name, status: 'M', detail: `${c.count} replacement(s)`, open: () => {
    const l = monaco.editor.createModel(c.text, c.lang || undefined); const n = monaco.editor.createModel(c.next, c.lang || undefined);
    openDiff({ title: `Preview: ${basename(c.name)}`, left: l, right: n, leftName: `${c.name} (current)`, rightName: `${c.name} (after replace)`, owned: [l, n] });
  } }));
  const label = `“${S.find}” → “${S.replace}”`;
  return openChangeset({ title: 'Replace preview', heading: 'Replace preview', subtitle: `${total} replacement(s) in ${changes.length} file(s) · ${label}${skipped ? ` · ${skipped} read-only or lossy file(s) skipped` : ''}`, entries,
    actions: [{ label: 'Apply All', primary: true, run: async (doc) => { await wb.closeDoc(doc.id); await applyPreview(changes); } }] });
}
async function applyPreview(changes) {
  let done = 0; const stale = [];
  for (const c of changes) {
    if (c.doc) {
      if (c.doc.model.isDisposed() || c.doc.model.getAlternativeVersionId() !== c.version) { stale.push(basename(c.name)); continue; }
      const m = c.doc.model; m.pushStackElement(); m.pushEditOperations([], [{ range: m.getFullModelRange(), text: c.next }], () => null); m.pushStackElement(); done++;
    } else {
      const now = await invoke('fs:read', c.name, {}).catch(() => null);
      if (now?.text !== c.text) { stale.push(basename(c.name)); continue; }
      const w = await invoke('fs:write', c.name, c.next, { encoding: c.file.encoding, eol: c.file.mixedEol ? null : c.file.eol, bom: c.file.bom }); if (w.ok) done++; else stale.push(basename(c.name));
    }
  }
  toast(`Replaced in ${done} file(s)${stale.length ? `; not changed because they were edited since the preview or failed to save: ${stale.join(', ')}` : ''}`, stale.length ? 'err' : 'ok', { timeout: 8000 });
}

// ---- view
function renderView(body) {
  const tgl = (key, label, title) => { const b = el('button', { class: 'tgl' + (S[key] ? ' on' : ''), title, 'aria-pressed': String(!!S[key]), onclick: () => { S[key] = !S[key]; b.classList.toggle('on', S[key]); b.setAttribute('aria-pressed', String(S[key])); } }, label); return b; };
  const dl = (id, list) => el('datalist', { id }, ...list.map((v) => el('option', { value: v })));
  const find = el('input', { class: 'input', id: 'search-find', placeholder: 'Find', value: S.find, list: 'dl-find', spellcheck: 'false', 'aria-label': 'Find' });
  const rep = el('input', { class: 'input', placeholder: 'Replace', value: S.replace, list: 'dl-rep', spellcheck: 'false', 'aria-label': 'Replace' });
  const folder = el('input', { class: 'input', placeholder: state.folder || 'Folder(s), separated by ;', value: S.folder, list: 'dl-folder', 'aria-label': 'Folder' });
  const inc = el('input', { class: 'input', placeholder: 'e.g. *.java, src/**/*.ts', value: S.include, list: 'dl-inc' });
  const exc = el('input', { class: 'input', placeholder: 'e.g. *.min.js, dist/**', value: S.exclude });
  const scope = el('select', { class: 'input', 'aria-label': 'Scope' }, ...[['document', 'Current document'], ['open', 'All open documents'], ['folder', 'Folder (Find in Files)']].map(([v, l]) => el('option', { value: v, selected: S.scope === v }, l)));
  const folderFields = el('div', {}, el('div', { class: 'field' }, el('label', {}, 'Folder'), folder), el('div', { class: 'field' }, el('label', {}, 'Files to include'), inc), el('div', { class: 'field' }, el('label', {}, 'Files to exclude'), exc), el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: state.settings['search.includeHidden'] !== false, onchange: (e) => saveSettings({ 'search.includeHidden': e.target.checked }) }), 'Include hidden files and folders'));
  const inSel = el('label', { class: 'check' }, el('input', { type: 'checkbox', checked: S.inSelection, onchange: (e) => { S.inSelection = e.target.checked; } }), 'In selection only');
  const sync = () => { Object.assign(S, { find: find.value, replace: rep.value, folder: folder.value, include: inc.value, exclude: exc.value, scope: scope.value }); folderFields.style.display = S.scope === 'folder' ? '' : 'none'; inSel.style.display = S.scope === 'document' ? '' : 'none'; };
  [find, rep, folder, inc, exc, scope].forEach((i) => i.addEventListener('input', sync)); scope.addEventListener('change', sync);
  const run = async (what) => {
    sync(); if (!S.find) return find.focus();
    remember('find', S.find); if (what === 'replace') remember('replace', S.replace); if (S.scope === 'folder') { remember('folder', S.folder); remember('include', S.include); }
    const docsFor = () => (S.scope === 'document' ? [wb.activeDoc()].filter((d) => d?.kind === 'text') : wb.allTextDocs());
    if (what === 'find') return S.scope === 'folder' ? startFolderSearch() : findAllInDocs(docsFor());
    if (what === 'replace') {
      if (S.scope === 'folder') return replaceInFolder();
      let n = 0; for (const d of docsFor()) { if (d.readOnly) continue; n += replaceAllInDoc(d); } toast(`Replaced ${n} occurrence(s)`, n ? 'ok' : 'info', { timeout: 2500 }); return;
    }
    if (what === 'count') { if (S.scope === 'folder') return startFolderSearch(); const n = docsFor().reduce((a, d) => a + (docMatches(d)?.length || 0), 0); toast(`${n} match(es)`, 'info', { timeout: 2500 }); return; }
    if (what === 'mark') { let n = 0; for (const d of docsFor()) { const ms = docMatches(d) || []; const lines = ms.map((x) => d.model.getPositionAt(x.start).lineNumber); n += new Set(lines).size; setBookmarks(d, [...bookmarkedLines(d), ...lines]); } toast(`Bookmarked ${n} line(s)`, 'ok', { timeout: 2000 }); }
  };
  find.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); run('find'); } });
  rep.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.ctrlKey) { e.preventDefault(); run('replace'); } });
  body.append(
    dl('dl-find', history.find), dl('dl-rep', history.replace), dl('dl-folder', history.folder), dl('dl-inc', history.include),
    el('div', { class: 'field', style: { marginTop: '8px' } }, el('label', {}, 'Scope'), scope),
    el('div', { class: 'field' }, el('label', {}, 'Find'), el('div', { class: 'input-wrap' }, find, el('div', { class: 'toggles' }, tgl('matchCase', 'Aa', 'Match case'), tgl('wholeWord', 'ab', 'Whole word'), tgl('isRegex', '.*', 'Regular expression (ECMAScript; multi-line, lookbehind, named groups)'), tgl('extended', '\\n', 'Extended: \\n \\r \\t \\0 \\xHH \\uHHHH escapes')))),
    el('div', { class: 'field' }, el('label', {}, 'Replace'), rep, el('div', { class: 'muted small' }, 'Regex: $1 or \\1 for groups, \\U…\\E / \\L…\\E to change case.')),
    inSel, folderFields,
    el('div', { class: 'btn-row' }, el('button', { class: 'btn primary', onclick: () => run('find') }, 'Find All'), el('button', { class: 'btn', onclick: () => run('replace') }, 'Replace All'), el('button', { class: 'btn', title: 'Show every file and change before replacing', onclick: () => { sync(); if (!S.find) return find.focus(); previewReplace(); } }, 'Preview Replace'), el('button', { class: 'btn', onclick: () => run('count') }, 'Count'), el('button', { class: 'btn', onclick: () => run('mark') }, 'Bookmark Lines'), el('button', { class: 'btn', onclick: () => { if (currentSearch) invoke('search:cancel', currentSearch); } }, 'Stop')),
  );
  sync();
  setTimeout(() => find.focus(), 0);
}

export function installSearch() {
  invoke('store:get', 'history').then((h) => { history = { find: [], replace: [], include: [], folder: [], ...h }; });
  registerView('search', 'Search', renderView);
  const open = (scope) => async (args) => {
    const ed = wb.activeEditor(); const m = ed?.getModel(); const sel = m && ed.getSelection();
    if (sel && !sel.isEmpty() && sel.startLineNumber === sel.endLineNumber) S.find = m.getValueInRange(sel);
    if (args?.folder) S.folder = args.folder;
    S.scope = scope; (await import('../app.mjs')).revealView('search'); refreshView('search');
  };
  registry.register('search.findInFiles', { title: 'Find in Files', category: 'Search', run: open('folder') });
  registry.register('search.replaceInFiles', { title: 'Replace in Files', category: 'Search', run: async (a) => { await open('folder')(a); setTimeout(() => document.querySelector('#sidebar-body input[placeholder="Replace"]')?.focus(), 30); } });
  registry.register('search.advanced', { title: 'Advanced Find / Replace in Document', category: 'Search', run: open('document') });
  registry.register('search.findInOpen', { title: 'Find in All Open Documents', category: 'Search', run: open('open') });
}
