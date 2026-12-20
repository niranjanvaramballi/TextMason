// Documents (one Monaco model per document, shared by views) and editor groups with tabs.
// FR-F01/F02/F05/F06/F07, FR-V01/V02/V03, FR-E01..E07, FR-B01.
import { el, icon, basename, dirname, extname, samePath, invoke, debounce, uid } from './util.mjs';
import { ask, toast, banner, removeBanner, quickPick } from './ui.mjs';
import { state, emitter } from './state.mjs';
import { detectLanguage } from './features/languages.mjs';
import { editorOptions, heavyOff } from './features/settings.mjs';

/* global monaco */
let untitledCounter = 0;
const closedStack = [];
export const docs = new Map(); // id -> Doc

// ------------------------------------------------------------------ Document
export class Doc {
  constructor(init) {
    Object.assign(this, { id: uid(), kind: 'text', path: null, title: '', encoding: state.settings['files.defaultEncoding'] || 'utf8', eol: defaultEol(), lossless: true, readOnly: false, diskMtime: 0, diskSize: 0, savedAlt: 1, deleted: false, tail: false, store: null, bookmarks: [] }, init);
    docs.set(this.id, this);
  }
  get dirty() { if (this.kind === 'merge') return !!this.session?.dirty; return this.kind === 'text' && this.model && !this.model.isDisposed() && this.model.getAlternativeVersionId() !== this.savedAlt; }
  get displayName() { return this.path ? basename(this.path) : this.title; }
  get language() { return this.model ? this.model.getLanguageId() : ''; }
  markSaved() { this.savedAlt = this.model.getAlternativeVersionId(); emitter.emit('doc:dirty', this); }
}
const defaultEol = () => (state.settings['files.eol'] === 'LF' ? 'LF' : state.settings['files.eol'] === 'CRLF' ? 'CRLF' : window.textmason.platform === 'win32' ? 'CRLF' : 'LF');
export const findDocByPath = (p) => [...docs.values()].find((d) => d.path && samePath(d.path, p));

function attachModel(doc, model) {
  doc.model = model;
  model.setEOL(doc.eol === 'CRLF' ? monaco.editor.EndOfLineSequence.CRLF : monaco.editor.EndOfLineSequence.LF);
  model.onDidChangeContent((e) => {
    emitter.emit('doc:changed', doc, e);
    if (doc.wasDirty !== doc.dirty) { doc.wasDirty = doc.dirty; emitter.emit('doc:dirty', doc); }
    journal(doc);
  });
  doc.wasDirty = false;
}

// ------------------------------------------------------------------ Hot exit journal (FR-F06)
const journalTimers = new Map();
export function journal(doc, immediate = false) {
  clearTimeout(journalTimers.get(doc.id));
  const run = () => {
    journalTimers.delete(doc.id);
    if (doc.kind !== 'text' || !doc.model || doc.model.isDisposed() || doc.store) return;
    if (!doc.dirty) return invoke('hotexit:remove', doc.id);
    return invoke('hotexit:write', doc.id, { id: doc.id, path: doc.path, title: doc.title, text: doc.model.getValue(), encoding: doc.encoding, eol: doc.eol, language: doc.language, diskMtime: doc.diskMtime, diskSize: doc.diskSize, time: Date.now() });
  };
  if (immediate) return run();
  journalTimers.set(doc.id, setTimeout(run, 1000));
}
export async function flushJournals() { const ps = []; for (const d of docs.values()) if (d.kind === 'text') ps.push(journal(d, true)); await Promise.all(ps); }

// ------------------------------------------------------------------ Open / create
export function newUntitled({ text = '', language = null, title = null } = {}) {
  untitledCounter++;
  const doc = new Doc({ title: title || `Untitled-${untitledCounter}`, untitledN: untitledCounter });
  const model = monaco.editor.createModel(text, language || 'plaintext', monaco.Uri.parse(`untitled:/${doc.title.replace(/[^\w.-]/g, '_')}-${doc.id}`));
  attachModel(doc, model); if (text) doc.savedAlt = -1; // templates count as unsaved
  return doc;
}

async function readFull(p, opts) {
  const r = await invoke('fs:read', p, opts);
  if (r.chunked) { const parts = []; for (let i = 0; i < r.chunked.count; i++) parts.push(await invoke('fs:readChunk', r.chunked.id, i)); r.text = parts.join(''); }
  return r;
}

/** Open a file path as a document (text, large viewer or hex). Returns the Doc or null. */
export async function openPath(p, { encoding = null, force = false, asKind = null } = {}) {
  const existing = findDocByPath(p); if (existing && !encoding && !asKind) return existing;
  let r;
  try { r = await readFull(p, { encoding, force }); }
  catch (e) { toast(`Cannot open ${basename(p)}: ${e.message}`, 'err'); emitter.emit('recent:failed', p); return null; }
  emitter.emit('recent:add', p);
  if (asKind === 'hex' || (r.binary && !force)) return new Doc({ kind: 'hex', path: p, diskSize: r.size, diskMtime: r.mtime, title: basename(p) });
  if (r.large) return new Doc({ kind: 'large', path: p, diskSize: r.size, diskMtime: r.mtime, title: basename(p) });
  const doc = existing || new Doc({ path: p });
  Object.assign(doc, { encoding: r.encoding, bom: r.bom, eol: r.eol, lossless: r.lossless, readOnly: r.readonly || !r.lossless, diskMtime: r.mtime, diskSize: r.size, mixedEol: r.mixedEol });
  const uri = monaco.Uri.file(p);
  let model = monaco.editor.getModel(uri);
  const lang = detectLanguage(p, r.text.slice(0, 300));
  if (model) { // adopt a shadow model (Java navigation) or reinterpret with new encoding
    if (model.getValue() !== r.text) model.setValue(r.text);
    monaco.editor.setModelLanguage(model, lang);
    emitter.emit('shadow:adopt', uri.toString());
  } else model = monaco.editor.createModel(r.text, lang, uri);
  if (!existing) attachModel(doc, model); else doc.model = model;
  model.setEOL(doc.eol === 'CRLF' ? monaco.editor.EndOfLineSequence.CRLF : monaco.editor.EndOfLineSequence.LF);
  doc.markSaved();
  emitter.emit('doc:opened', doc);
  return doc;
}

export function showDocBanners(doc) {
  if (doc.kind !== 'text') return;
  if (!doc.lossless) banner(`${doc.displayName}: this file did not decode cleanly as ${doc.encoding}. Opened read-only to protect its bytes.`, 'warn', [
    { label: 'Reopen with Encoding…', run: () => import('./app.mjs').then((a) => a.runCommand('file.reopenWithEncoding')) },
    { label: 'Hex View', run: () => import('./app.mjs').then((a) => a.runCommand('view.hex')) },
    { label: 'Edit anyway', run: () => { doc.readOnly = false; emitter.emit('doc:readonly', doc); } },
  ], 'lossy-' + doc.id);
  if (doc.mixedEol) banner(`${doc.displayName} has mixed line endings. They will be saved as ${doc.eol}.`, 'warn', [], 'eol-' + doc.id);
}

// ------------------------------------------------------------------ Save (NFR-03, FR-E07)
export async function saveDoc(doc, { saveAs = false } = {}) {
  if (doc.kind !== 'text') return doc.save ? doc.save({ saveAs }) : false;
  if (doc.store) return saveStoreDoc(doc);
  if (doc.remote) return doc.remote.save(doc, { saveAs }); // ---- remote: a file on an FTP/SFTP server (features/remote.mjs)
  let p = doc.path;
  if (!p || saveAs) {
    p = await invoke('dialog:save', { defaultPath: doc.path || (state.folder ? state.folder + (window.textmason.platform === 'win32' ? '\\' : '/') : '') + doc.displayName });
    if (!p) return false;
  }
  emitter.emit('doc:willSave', doc);
  let text = doc.model.getValue();
  let opts = { encoding: doc.encoding, eol: doc.eol, bom: doc.bom !== false };
  let res = await writeText(p, text, opts);
  if (!res.ok && res.error === 'unrepresentable') {
    const b = await ask(`Some characters cannot be saved in ${doc.encoding}: ${res.chars.join(' ')}`, ['Save as UTF-8', 'Replace with ?', 'Cancel'], { type: 'warning', detail: 'Choose how to handle characters that the current encoding cannot represent.' });
    if (b === 2) return false;
    res = await writeText(p, text, { ...opts, onUnrepresentable: b === 0 ? 'utf8' : 'replace' });
    if (res.ok && b === 0) doc.encoding = 'utf8';
  }
  if (!res.ok && res.error === 'readonly') {
    const b = await ask(`${basename(p)} is read-only.`, ['Clear read-only and save', 'Save As…', 'Cancel'], { type: 'warning' });
    if (b === 2) return false; if (b === 1) return saveDoc(doc, { saveAs: true });
    res = await writeText(p, text, { ...opts, clearReadonly: true });
  }
  if (!res.ok) { toast(`Save failed: ${res.message || res.error}`, 'err', { timeout: 8000 }); return false; }
  const wasPath = doc.path; doc.path = p; doc.diskMtime = res.mtime; doc.diskSize = res.size; doc.deleted = false; doc.readOnly = false;
  if (!wasPath || !samePath(wasPath, p)) { // move model to new URI
    const old = doc.model; const m = monaco.editor.createModel(old.getValue(), detectLanguage(p, old.getValue().slice(0, 300)), monaco.Uri.file(p));
    attachModel(doc, m); emitter.emit('doc:modelReplaced', doc, old); old.dispose(); emitter.emit('recent:add', p);
  }
  doc.markSaved(); invoke('hotexit:remove', doc.id); removeBanner('eol-' + doc.id);
  emitter.emit('doc:saved', doc);
  return true;
}
async function writeText(p, text, opts) {
  const CH = 4 * 1024 * 1024;
  if (text.length <= CH) return invoke('fs:write', p, text, opts);
  const id = await invoke('fs:writeBegin'); for (let i = 0; i < text.length; i += CH) await invoke('fs:writeChunk', id, text.slice(i, i + CH));
  return invoke('fs:writeEnd', id, p, opts);
}
async function saveStoreDoc(doc) {
  try {
    const { stripJsonComments } = await import('/core/jsonc.mjs');
    const value = JSON.parse(stripJsonComments(doc.model.getValue()));
    await invoke('store:set', doc.store, value); doc.markSaved(); emitter.emit('store:changed', doc.store, value); toast(`Saved ${doc.title}`, 'ok', { timeout: 1500 });
    return true;
  } catch (e) { toast(`Invalid JSON: ${e.message}`, 'err'); return false; }
}
export async function openStoreDoc(name) {
  const existing = [...docs.values()].find((d) => d.store === name); if (existing) return existing;
  const value = await invoke('store:get', name);
  const doc = new Doc({ store: name, title: name + '.json' });
  const header = { settings: '// TextMason user settings. Save (Ctrl+S) to apply.\n', keybindings: '// Keybinding overrides: [{ "key": "Ctrl+Shift+X", "command": "text.upper" }]. Prefix a command with "-" to remove a default.\n', languages: '// User Defined Languages. See docs/USER_GUIDE.md#user-defined-languages. Save to reload.\n', tools: '// User tools. action: output | newdoc | filter | none. Macros: $(FilePath) $(FileDir) $(FileName) $(FileNameNoExt) $(FileExt) $(CurLine) $(CurCol) $(CurWord) $(SelText) $(WorkspaceDir)\n', clips: '// Clip library. $SEL$ = selected text, $CARET$ = caret position after insert.\n', snippets: '// Snippets: { "language", "prefix", "body", "description" }. Use $1, $2, ${1:default} and $0 for tab stops.\n', macros: '// Saved macros.\n' }[name] || '';
  const model = monaco.editor.createModel(header + JSON.stringify(value, null, 2), 'json', monaco.Uri.parse(`textmason-store:/${name}.json`));
  attachModel(doc, model); doc.markSaved();
  return doc;
}

export async function reloadDoc(doc, { undoable = true } = {}) {
  if (doc.kind !== 'text' || !doc.path) return;
  const r = await readFull(doc.path, { encoding: doc.encoding });
  if (r.text == null) return;
  const m = doc.model;
  if (undoable) m.pushEditOperations([], [{ range: m.getFullModelRange(), text: r.text }], () => null); else m.setValue(r.text);
  Object.assign(doc, { diskMtime: r.mtime, diskSize: r.size, deleted: false });
  doc.markSaved();
}

// ------------------------------------------------------------------ Groups & tabs
/** BUG-014: detach a model with word-occurrence highlighting paused so in-flight requests never see a null model. */
function detachModel(editor) { if (!editor.getModel()) return; editor.updateOptions({ occurrencesHighlight: 'off' }); editor.setModel(null); }
export const groups = []; // [{id, el, tabsEl, editor, customHost, tabs:[docId], active, viewStates:Map}]
let focusedGroup = 0;
export const activeGroup = () => groups[focusedGroup] || groups[0];
export const activeDoc = () => { const g = activeGroup(); return g?.active ? docs.get(g.active) : null; };
export const activeEditor = () => activeGroup()?.editor;
export const otherGroupIndex = () => (groups.length > 1 ? 1 - focusedGroup : -1);

let parkedGroup = null; // re-used instead of disposing Monaco editors mid-session (avoids disposed-service errors)
export function createGroup() {
  if (parkedGroup) { const g = parkedGroup; parkedGroup = null; g.id = groups.length; g.el.dataset.group = g.id; document.getElementById('groups').append(g.el); groups.push(g); g.editor.updateOptions(editorOptions()); g.editor.layout(); return g; }
  const idx = groups.length;
  const tabsEl = el('div', { class: 'tabs', role: 'tablist' });
  const editorHost = el('div', { class: 'editor-host' });
  const customHost = el('div', { class: 'custom-host' });
  const empty = el('div', { class: 'empty-state', html: `${icon('logo', 'logo')}<div style="font-size:15px;color:var(--fg)">TextMason</div><div class="muted small" style="margin:-4px 0 8px">Shape Your Text. Your Way.</div><table class="small"><tr><td>Command Palette</td><td><kbd>Ctrl+Shift+P</kbd></td></tr><tr><td>Open File</td><td><kbd>Ctrl+O</kbd></td></tr><tr><td>Open Folder</td><td><kbd>Ctrl+K</kbd> <kbd>Ctrl+O</kbd></td></tr><tr><td>Quick Open</td><td><kbd>Ctrl+P</kbd></td></tr><tr><td>Find in Files</td><td><kbd>Ctrl+Shift+F</kbd></td></tr></table>` });
  const area = el('div', { class: 'editor-area' }, editorHost, customHost, empty);
  const gEl = el('div', { class: 'group', 'data-group': idx }, tabsEl, area);
  document.getElementById('groups').append(gEl);
  const editor = monaco.editor.create(editorHost, { ...editorOptions(), model: null, automaticLayout: true });
  const g = { id: idx, el: gEl, tabsEl, editor, customHost, tabs: [], active: null, viewStates: new Map(), custom: null };
  groups.push(g);
  editor.onDidFocusEditorText(() => { if (groups.includes(g)) focusGroup(groups.indexOf(g)); });
  gEl.addEventListener('mousedown', () => { if (groups.includes(g)) focusGroup(groups.indexOf(g)); }, true);
  editor.onDidChangeCursorPosition(() => groups.includes(g) && emitter.emit('cursor', g));
  editor.onDidChangeCursorSelection(() => groups.includes(g) && emitter.emit('selection', g));
  editor.onDidScrollChange((e) => groups.includes(g) && emitter.emit('scroll', g, e));
  tabsEl.addEventListener('dragover', (e) => { if (e.dataTransfer.types.includes('textmason/tab')) e.preventDefault(); });
  tabsEl.addEventListener('drop', (e) => { const data = e.dataTransfer.getData('textmason/tab'); if (!data) return; e.preventDefault(); const { docId, from } = JSON.parse(data); if (from !== groups.indexOf(g)) moveTab(docId, from, groups.indexOf(g)); });
  emitter.emit('group:created', g);
  return g;
}

export function focusGroup(i) {
  if (i === focusedGroup || !groups[i]) return;
  focusedGroup = i; groups.forEach((g, k) => g.el.classList.toggle('focused', k === i));
  emitter.emit('active', activeDoc(), activeGroup());
}

export function renderTabs(g) {
  g.tabsEl.innerHTML = '';
  g.el.classList.toggle('has-tabs', g.tabs.length > 0);
  for (const id of g.tabs) {
    const d = docs.get(id); if (!d) continue;
    const tab = el('div', { class: `tab${id === g.active ? ' active' : ''}${d.dirty ? ' dirty' : ''}${d.deleted ? ' deleted' : ''}${d.readOnly ? ' readonly' : ''}`, role: 'tab', 'aria-selected': id === g.active, title: d.path || d.title, draggable: 'true' },
      el('span', { class: 'name' }, tabLabel(d)),
      el('button', { class: 'close', title: 'Close', html: icon('close', 'sm'), onclick: (e) => { e.stopPropagation(); closeDoc(id, groups.indexOf(g)); } }));
    tab.addEventListener('click', () => showDoc(id, groups.indexOf(g)));
    tab.addEventListener('auxclick', (e) => { if (e.button === 1) closeDoc(id, groups.indexOf(g)); });
    tab.addEventListener('contextmenu', (e) => { e.preventDefault(); emitter.emit('tab:context', { x: e.clientX, y: e.clientY, doc: d, group: groups.indexOf(g) }); });
    tab.addEventListener('dragstart', (e) => { e.dataTransfer.setData('textmason/tab', JSON.stringify({ docId: id, from: groups.indexOf(g) })); });
    tab.addEventListener('dragover', (e) => { if (e.dataTransfer.types.includes('textmason/tab')) { e.preventDefault(); tab.classList.add('drag-over'); } });
    tab.addEventListener('dragleave', () => tab.classList.remove('drag-over'));
    tab.addEventListener('drop', (e) => { tab.classList.remove('drag-over'); const data = e.dataTransfer.getData('textmason/tab'); if (!data) return; e.preventDefault(); e.stopPropagation(); const { docId, from } = JSON.parse(data); const gi = groups.indexOf(g); if (from !== gi) moveTab(docId, from, gi); const t = g.tabs; t.splice(t.indexOf(docId), 1); t.splice(t.indexOf(id), 0, docId); renderTabs(g); });
    g.tabsEl.append(tab);
  }
  g.tabsEl.querySelector('.tab.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}
const tabLabel = (d) => { // disambiguate same file names
  if (!d.path) return d.displayName + (d.kind === 'diff' ? '' : '');
  const same = [...docs.values()].filter((x) => x !== d && x.path && basename(x.path) === basename(d.path));
  const suffix = d.kind === 'hex' ? ' [hex]' : d.kind === 'large' ? ' [large]' : d.kind === 'preview' ? ' [preview]' : '';
  return (same.length ? `${basename(d.path)} — ${basename(dirname(d.path))}` : basename(d.path)) + suffix;
};
export const renderAllTabs = () => groups.forEach(renderTabs);

/** Show a doc in a group (adds the tab if needed). */
export function showDoc(docId, gi = focusedGroup, { focus = true, position = null, selection = null } = {}) {
  const g = groups[gi]; const doc = docs.get(docId); if (!g || !doc) return;
  if (g.active && g.active !== docId) { const prev = docs.get(g.active); if (prev?.kind === 'text') g.viewStates.set(g.active, g.editor.saveViewState()); }
  if (!g.tabs.includes(docId)) { const at = g.active ? g.tabs.indexOf(g.active) + 1 : g.tabs.length; g.tabs.splice(at, 0, docId); }
  g.active = docId;
  if (g.custom) { g.custom.dispose?.(); g.custom = null; g.customHost.innerHTML = ''; }
  if (doc.kind === 'text') {
    g.el.classList.remove('custom');
    if (g.editor.getModel() !== doc.model) g.editor.setModel(doc.model);
    const big = doc.model.getValueLength() > (state.settings['files.heavyFeaturesOffMB'] || 10) * 1024 * 1024;
    g.editor.updateOptions({ ...editorOptions(), ...(big ? heavyOff : {}), readOnly: !!doc.readOnly, columnSelection: !!state.blockSelect, ...(state.blockSelect ? { wordWrap: 'off', dragAndDrop: false } : {}) });
    const vs = g.viewStates.get(docId); if (vs) g.editor.restoreViewState(vs);
    if (selection) { g.editor.setSelection(selection); g.editor.revealRangeInCenterIfOutsideViewport(selection); }
    else if (position) { g.editor.setPosition(position); g.editor.revealPositionInCenterIfOutsideViewport(position); }
    if (focus) g.editor.focus();
  } else {
    // detach the text model with occurrence highlighting paused, so in-flight requests do not hit a null model (BUG-014)
    g.el.classList.add('custom'); detachModel(g.editor);
    g.mountSeq = (g.mountSeq || 0) + 1; // CR-U10: async mounts check this so a stale mount never draws into another tab
    emitter.emit('custom:mount', { doc, group: g, host: g.customHost, position, seq: g.mountSeq });
  }
  focusGroup(gi); renderTabs(g);
  emitter.emit('active', doc, g);
  showDocBanners(doc);
}

export async function openAndShow(p, opts = {}) {
  const doc = await openPath(p, opts); if (!doc) return null;
  let gi = opts.group ?? focusedGroup;
  if (opts.group == null) { const where = groups.findIndex((g) => g.tabs.includes(doc.id)); if (where >= 0 && where !== focusedGroup && !groups[focusedGroup].tabs.includes(doc.id)) gi = where; }
  showDoc(doc.id, gi, opts);
  return doc;
}

export async function closeDoc(docId, gi = focusedGroup, { force = false } = {}) {
  const g = groups[gi]; const doc = docs.get(docId); if (!g || !doc) return true;
  const elsewhere = groups.some((x, k) => k !== gi && x.tabs.includes(docId));
  if (!force && !elsewhere && doc.dirty) {
    const b = await ask(`Do you want to save the changes you made to ${doc.displayName}?`, ['Save', "Don't Save", 'Cancel'], { type: 'warning', detail: "Your changes will be lost if you don't save them." });
    if (b === 2) return false; if (b === 0 && !(await saveDoc(doc))) return false;
  }
  const idx = g.tabs.indexOf(docId); if (idx < 0) return true;
  g.tabs.splice(idx, 1); g.viewStates.delete(docId);
  if (g.active === docId) { g.active = null; const next = g.tabs[Math.min(idx, g.tabs.length - 1)]; if (next) showDoc(next, gi, { focus: true }); else { if (g.custom) { g.custom.dispose?.(); g.custom = null; } g.customHost.innerHTML = ''; g.el.classList.remove('custom'); detachModel(g.editor); emitter.emit('active', null, g); } }
  renderTabs(g);
  if (!elsewhere) {
    if (doc.path && doc.kind === 'text') closedStack.push(doc.path);
    docs.delete(docId); invoke('hotexit:remove', docId); emitter.emit('doc:closed', doc);
    removeBanner('lossy-' + doc.id); removeBanner('eol-' + doc.id); removeBanner('changed-' + doc.id);
    // dispose after language-worker requests for this model have settled (BUG-014: TS worker 'modelInfo' null race)
    setTimeout(() => { if (doc.model && !doc.model.isDisposed() && !groups.some((x) => x.editor.getModel() === doc.model) && ![...docs.values()].some((o) => o.model === doc.model || o.left === doc.model || o.right === doc.model)) doc.model.dispose(); }, 1500);
  }
  if (gi === 1 && g.tabs.length === 0 && groups.length > 1) unsplit();
  return true;
}
export const popClosed = () => closedStack.pop();

export function moveTab(docId, from, to) {
  if (!groups[to]) return;
  const fg = groups[from]; fg.tabs.splice(fg.tabs.indexOf(docId), 1); if (fg.active === docId) { fg.active = null; const n = fg.tabs[fg.tabs.length - 1]; if (n) showDoc(n, from, { focus: false }); else { detachModel(fg.editor); fg.el.classList.remove('custom'); } }
  renderTabs(fg); showDoc(docId, to);
  if (from === 1 && !fg.tabs.length) unsplit();
}

// ------------------------------------------------------------------ Split / clone / sync scroll
export function split(orientation = null) {
  if (groups.length < 2) { createGroup(); }
  if (orientation) document.getElementById('groups').className = orientation;
  const d = activeDoc(); if (d && !groups[1].tabs.length) showDoc(d.id, 1); // clone current doc (FR-V02)
  return groups[1];
}
export function unsplit() {
  if (groups.length < 2) return;
  const g = groups.pop(); for (const id of g.tabs) if (!groups[0].tabs.includes(id)) groups[0].tabs.push(id);
  setSyncScroll(false); if (g.custom) { g.custom.dispose?.(); g.custom = null; }
  try { g.editor.trigger('textmason', 'hideSuggestWidget'); g.editor.trigger('textmason', 'closeFindWidget'); } catch { /* none open */ }
  detachModel(g.editor); g.el.remove(); focusedGroup = 0; renderTabs(groups[0]);
  g.tabs = []; g.active = null; g.viewStates.clear(); g.el.classList.remove('custom', 'focused', 'has-tabs'); g.customHost.innerHTML = ''; parkedGroup = g;
  emitter.emit('active', activeDoc(), activeGroup());
}
export function cloneToOther() {
  const d = activeDoc(); if (!d) return; if (groups.length < 2) createGroup();
  showDoc(d.id, otherGroupIndex() < 0 ? 1 : otherGroupIndex());
}
let syncSub = null;
export function setSyncScroll(on) {
  syncSub?.forEach((s) => s.dispose()); syncSub = null; state.syncScroll = !!on;
  if (!on || groups.length < 2) { emitter.emit('status'); return; }
  const [a, b] = groups.map((g) => g.editor);
  const topLine = (ed) => ed.getVisibleRanges()[0]?.startLineNumber || 1;
  const delta = topLine(a) - topLine(b); let lock = false;
  const link = (src, dst, sign) => src.onDidScrollChange((e) => {
    if (lock || !e.scrollTopChanged && !e.scrollLeftChanged) return; lock = true;
    const top = dst.getTopForLineNumber(Math.max(1, topLine(src) - sign * delta)) + (src.getScrollTop() - src.getTopForLineNumber(topLine(src)));
    if (Number.isFinite(top)) dst.setScrollTop(Math.max(0, top)); if (Number.isFinite(src.getScrollLeft())) dst.setScrollLeft(src.getScrollLeft()); lock = false;
  });
  syncSub = [link(a, b, 1), link(b, a, -1)]; emitter.emit('status');
}

// ------------------------------------------------------------------ Document switcher (Ctrl+Tab MRU, FR-V07)
const mru = [];
emitter.on('active', (d) => { if (!d) return; const i = mru.indexOf(d.id); if (i >= 0) mru.splice(i, 1); mru.unshift(d.id); });
emitter.on('doc:closed', (d) => { const i = mru.indexOf(d.id); if (i >= 0) mru.splice(i, 1); });
export async function switchDocument(back = false) {
  const items = mru.filter((id) => docs.has(id)).map((id) => { const d = docs.get(id); return { label: (d.dirty ? '● ' : '') + d.displayName, description: d.path || '', id }; });
  if (items.length < 2 && !items.length) return;
  const pick = await quickPick(items.length > 1 ? [...items.slice(back ? -1 : 1), ...items.slice(0, back ? -1 : 1)] : items, { placeholder: 'Switch to document', matchOnDescription: true });
  if (pick) { const gi = groups.findIndex((g) => g.tabs.includes(pick.id)); showDoc(pick.id, gi >= 0 ? gi : focusedGroup); }
}

export const allTextDocs = () => [...docs.values()].filter((d) => d.kind === 'text');
export const debouncedSaveSession = debounce(() => emitter.emit('session:save'), 1500);
