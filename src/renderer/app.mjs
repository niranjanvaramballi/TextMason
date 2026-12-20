// TextMason workbench bootstrap.
import { state, emitter } from './state.mjs';
import { registry, keybindings, DEFAULT_KEYMAP } from './commands.mjs';
import { el, icon, invoke, on, debounce, basename, dirname, extname, samePath } from './util.mjs';
import { quickPick, inputBox, toast, ask, banner, removeBanner, contextMenu, infoDialog, isOverlayOpen, formDialog } from './ui.mjs';
import * as wb from './workbench.mjs';
import { defineThemes, applyTheme, editorOptions, saveSettings, settingsDialog } from './features/settings.mjs';
import { detectLanguage, languageItems, loadUserLanguages, loadSnippets } from './features/languages.mjs';
import { installKeyboard } from './features/keyboard.mjs';
import { installStatusbar } from './features/statusbar.mjs';
import { installPalette } from './features/palette.mjs';
import { installTextCommands } from './features/textCommands.mjs';
import { installBookmarks } from './features/bookmarks.mjs';
import { installSidebar, showView } from './features/sidebar.mjs';
import { installPanel, showPanel } from './features/panel.mjs';
import { installSearch } from './features/search.mjs';
import { installTools } from './features/tools.mjs';
import { installCustomEditors } from './features/customEditors.mjs';
import { installCompare } from './features/compare.mjs';
import { installMerge } from './features/merge.mjs';
import { installGit } from './features/git.mjs';
import { installBreadcrumbs } from './features/breadcrumbs.mjs';
import { installJavaNav } from './features/javaNav.mjs';
import { applyEditorConfig } from './features/editorconfig.mjs';
import { applyDocClass, installDocClasses } from './features/docClasses.mjs';
import { installSpellcheck } from './features/spellcheck.mjs'; // ---- spell check
import { installExtensions } from './features/extensions.mjs'; // ---- extensions
import { installDebug } from './features/debug.mjs'; // ---- debug
import { installLsp } from './features/lsp.mjs'; // ---- lsp
import { installRemote } from './features/remote.mjs'; // ---- remote
import { installAi } from './features/ai.mjs'; // ---- ai
/* global monaco */

export const runCommand = (id, args) => registry.run(id, args, { source: 'ui' });

export async function start() {
  state.info = await invoke('app:info');
  state.settings = await invoke('store:get', 'settings');
  document.body.classList.add('platform-' + state.info.platform);
  defineThemes(); applyTheme();
  monaco.editor.registerEditorOpener({ openCodeEditor: (_src, resource, sel) => { openResource(resource, sel); return true; } });

  buildActivityBar();
  wb.createGroup(); wb.focusGroup(0); wb.groups[0].el.classList.add('focused');
  installKeyboard(); installStatusbar(); installPalette(); installTextCommands(); installBookmarks();
  installSidebar(); installPanel(); installSearch(); installTools(); installCustomEditors(); installCompare(); installDocClasses(); installSpellcheck(); installMerge(); installGit(); installBreadcrumbs(); installJavaNav();
  registerCoreCommands(); wireEvents(); installSashes(); installDragDrop();
  installExtensions(); // ---- extensions
  installDebug(); // ---- debug
  installLsp(); // ---- lsp
  installRemote(); // ---- remote
  installAi(); // ---- ai
  const kb = await invoke('store:get', 'keybindings'); keybindings.load(Array.isArray(kb) ? kb : []); pushKeymapToMenu();
  await loadUserLanguages(); await loadSnippets();
  applyLayout();
  await restoreSession();
  const files = state.info.argvFiles || []; for (const f of files) await openFileAt(f.path, f.line, f.column);
  emitter.emit('ready');
}

function pushKeymapToMenu() { const m = {}; for (const [id, keys] of keybindings.byCommand) m[id] = keys[0]; invoke('menu:setKeymap', m); }

// ------------------------------------------------------------------ layout
const VIEWS = [['explorer', 'files', 'Explorer'], ['search', 'search', 'Search'], ['outline', 'outline', 'Outline / Function List'], ['git', 'git', 'Source Control'], ['debug', 'debug', 'Run and Debug'] /* ---- debug */, ['remote', 'remote', 'Remote'] /* ---- remote */, ['ai', 'ai', 'AI Assistant'] /* ---- ai */,['clips', 'clips', 'Clip Library'], ['macros', 'macro', 'Macros & Tools']];
function buildActivityBar() {
  const bar = document.getElementById('activitybar');
  for (const [id, ic, title] of VIEWS) bar.append(el('button', { 'data-view': id, title, 'aria-label': title, html: icon(ic), onclick: () => toggleView(id) }));
  bar.append(el('div', { class: 'spacer' }));
  bar.append(el('button', { title: 'Terminal', 'aria-label': 'Terminal', html: icon('terminal'), onclick: () => runCommand('terminal.toggle') }));
  bar.append(el('button', { title: 'Settings', 'aria-label': 'Settings', html: icon('settings'), onclick: (e) => contextMenu(e.clientX + 10, e.clientY - 120, [
    { label: 'Settings…', run: () => runCommand('workbench.openSettings') }, { label: 'Settings (JSON)', run: () => runCommand('workbench.openSettingsJson') },
    { label: 'Keyboard Shortcuts', run: () => runCommand('workbench.keybindings') }, { label: 'Color Theme…', run: () => runCommand('workbench.theme') }, { label: 'AI Assistant…', run: () => runCommand('ai.settings') } /* ---- ai */, '-', { label: 'Command Palette…', run: () => runCommand('workbench.commandPalette') }]) }));
}
let currentView = 'explorer';
function toggleView(id) {
  const hidden = document.body.classList.contains('no-sidebar');
  if (!hidden && currentView === id) { document.body.classList.add('no-sidebar'); saveSettings({ 'workbench.sideBar.visible': false }); }
  else { document.body.classList.remove('no-sidebar'); currentView = id; showView(id); saveSettings({ 'workbench.sideBar.visible': true }); }
  document.querySelectorAll('#activitybar [data-view]').forEach((b) => b.classList.toggle('active', !document.body.classList.contains('no-sidebar') && b.dataset.view === currentView));
}
export function revealView(id) { if (document.body.classList.contains('no-sidebar') || currentView !== id) toggleView(id); }
function applyLayout() {
  const s = state.settings;
  document.body.classList.toggle('no-sidebar', !s['workbench.sideBar.visible']);
  document.body.classList.toggle('no-panel', !s['workbench.panel.visible']);
  document.body.classList.toggle('no-statusbar', !s['workbench.statusBar.visible']);
  showView(currentView);
  document.querySelectorAll('#activitybar [data-view]').forEach((b) => b.classList.toggle('active', !!s['workbench.sideBar.visible'] && b.dataset.view === currentView));
}
function installSashes() {
  const drag = (sash, onMove) => sash.addEventListener('mousedown', (e) => {
    e.preventDefault(); sash.classList.add('dragging');
    const mm = (ev) => onMove(ev); const mu = () => { sash.classList.remove('dragging'); removeEventListener('mousemove', mm); removeEventListener('mouseup', mu); };
    addEventListener('mousemove', mm); addEventListener('mouseup', mu);
  });
  drag(document.getElementById('sash-sidebar'), (e) => document.documentElement.style.setProperty('--sidebar-w', Math.max(160, Math.min(700, e.clientX - 46)) + 'px'));
  drag(document.getElementById('sash-panel'), (e) => document.documentElement.style.setProperty('--panel-h', Math.max(80, Math.min(innerHeight - 160, innerHeight - 24 - e.clientY)) + 'px'));
}
function installDragDrop() { // FR-F08
  document.body.append(el('div', { class: 'drop-hint' }));
  let depth = 0;
  addEventListener('dragenter', (e) => { if (e.dataTransfer.types.includes('Files')) { depth++; document.body.classList.add('dragging-files'); } });
  addEventListener('dragleave', () => { if (--depth <= 0) { depth = 0; document.body.classList.remove('dragging-files'); } });
  addEventListener('dragover', (e) => { if (e.dataTransfer.types.includes('Files')) e.preventDefault(); });
  addEventListener('drop', async (e) => {
    depth = 0; document.body.classList.remove('dragging-files');
    if (!e.dataTransfer.files.length) return; e.preventDefault();
    for (const f of e.dataTransfer.files) { const p = window.textmason.pathForFile(f); if (!p) continue; const st = await invoke('fs:stat', p); if (st.isDir) await openFolder(p); else await wb.openAndShow(p); }
  });
}

// ------------------------------------------------------------------ navigation history (FR-ED14)
const nav = { back: [], fwd: [] };
export function pushNav() {
  const d = wb.activeDoc(); const ed = wb.activeEditor(); if (!d) return;
  const pos = d.kind === 'text' ? ed.getPosition() : null;
  const entry = { docId: d.id, path: d.path, pos };
  const last = nav.back[nav.back.length - 1];
  if (last && last.docId === entry.docId && last.pos && pos && Math.abs(last.pos.lineNumber - pos.lineNumber) < 3) return;
  nav.back.push(entry); if (nav.back.length > 100) nav.back.shift(); nav.fwd = [];
}
async function goNav(from, to) {
  const e = from.pop(); if (!e) return;
  const cur = wb.activeDoc(); if (cur) to.push({ docId: cur.id, path: cur.path, pos: cur.kind === 'text' ? wb.activeEditor().getPosition() : null });
  let doc = wb.docs.get(e.docId); if (!doc && e.path) doc = await wb.openPath(e.path); if (!doc) return;
  const gi = wb.groups.findIndex((g) => g.tabs.includes(doc.id));
  wb.showDoc(doc.id, gi >= 0 ? gi : undefined, { position: e.pos });
}

/** Open a monaco Uri (from definition providers / opener) at a selection. */
export async function openResource(resource, sel) {
  pushNav();
  const selection = sel && 'startLineNumber' in sel ? sel : sel && 'lineNumber' in sel ? new monaco.Range(sel.lineNumber, sel.column, sel.lineNumber, sel.column) : null;
  if (resource.scheme === 'file') { await wb.openAndShow(resource.fsPath, { selection }); return; }
  const doc = [...wb.docs.values()].find((d) => d.model && d.model.uri.toString() === resource.toString());
  if (doc) wb.showDoc(doc.id, undefined, { selection });
}
export async function openFileAt(p, line, column) {
  const st = await invoke('fs:stat', p);
  if (!st.exists) { const d = wb.newUntitled({ language: detectLanguage(p) }); d.pendingPath = p; d.title = basename(p); wb.showDoc(d.id); return; }
  if (st.isDir) return openFolder(p);
  pushNav();
  return wb.openAndShow(p, line ? { position: { lineNumber: line, column: column || 1 } } : {});
}

// ------------------------------------------------------------------ folder
export async function openFolder(p) {
  state.folder = p; emitter.emit('folder', p); emitter.emit('recent:addFolder', p);
  wb.debouncedSaveSession(); updateTitle();
}

function updateTitle() {
  const d = wb.activeDoc();
  const t = [d ? (d.dirty ? '● ' : '') + d.displayName : null, state.folder ? basename(state.folder) : null, 'TextMason'].filter(Boolean).join(' — ');
  invoke('win:setTitle', t);
}

// ------------------------------------------------------------------ events
function wireEvents() {
  on('command', (id) => runCommand(id));
  on('open-files', async (list) => { for (const f of list) await openFileAt(typeof f === 'string' ? f : f.path, f.line, f.column); });
  on('app:beforeClose', onBeforeClose);
  on('app:focus', checkDiskChanges);
  on('fs:changed', (info) => onDiskChange(info));
  emitter.on('active', () => { updateTitle(); watchOpenFiles(); wb.debouncedSaveSession(); });
  emitter.on('doc:dirty', (d) => { wb.renderAllTabs(); updateTitle(); if (!d.dirty) invoke('hotexit:remove', d.id); scheduleAutoSave(d); });
  emitter.on('doc:changed', (d) => scheduleAutoSave(d));
  emitter.on('doc:opened', (d) => { applyDocClass(d); applyEditorConfig(d); watchOpenFiles(); if (d.model) ensureLanguageLoaded(d.model.getLanguageId()); });
  emitter.on('doc:willSave', (d) => {
    const s = state.settings; const ec = d.editorconfig || {};
    const m = d.model; const edits = [];
    if ((d.classOpts?.trimTrailingWhitespace ?? s['files.trimTrailingWhitespace']) || ec.trim_trailing_whitespace === 'true') m.getLinesContent().forEach((l, i) => { const t = l.replace(/[ \t]+$/, ''); if (t !== l) edits.push({ range: new monaco.Range(i + 1, t.length + 1, i + 1, l.length + 1), text: '' }); });
    if ((s['files.insertFinalNewline'] || ec.insert_final_newline === 'true') && m.getLineContent(m.getLineCount()) !== '') { const l = m.getLineCount(); edits.push({ range: new monaco.Range(l, m.getLineMaxColumn(l), l, m.getLineMaxColumn(l)), text: m.getEOL() }); }
    if (edits.length) m.pushEditOperations([], edits, () => null);
  });
  emitter.on('doc:saved', () => { wb.renderAllTabs(); updateTitle(); });
  emitter.on('doc:closed', () => { watchOpenFiles(); wb.debouncedSaveSession(); });
  emitter.on('doc:readonly', (d) => { wb.groups.forEach((g) => { if (g.active === d.id) g.editor.updateOptions({ readOnly: !!d.readOnly }); }); wb.renderAllTabs(); });
  emitter.on('settings', () => { applyTheme(); wb.groups.forEach((g) => { const d = wb.docs.get(g.active); g.editor.updateOptions({ ...editorOptions(), readOnly: !!d?.readOnly, columnSelection: state.blockSelect }); }); applyLayoutFlags(); emitter.emit('status'); });
  emitter.on('store:changed', async (name, value) => {
    if (name === 'settings') { state.settings = value; emitter.emit('settings', value); }
    if (name === 'keybindings') { keybindings.load(Array.isArray(value) ? value : []); pushKeymapToMenu(); }
    if (name === 'languages') { const n = await loadUserLanguages(); toast(`Reloaded ${n} user language(s)`, 'ok'); }
    if (name === 'snippets') loadSnippets();
    emitter.emit('store:reload:' + name, value);
  });
  emitter.on('recent:add', (p) => updateRecent('files', p));
  emitter.on('recent:addFolder', (p) => updateRecent('folders', p));
  emitter.on('recent:failed', async (p) => { const r = await invoke('store:get', 'recent'); const i = r.files.findIndex((x) => samePath(x, p)); if (i >= 0) { r.files.push(r.files.splice(i, 1)[0]); invoke('store:set', 'recent', r); } }); // FR-F03
  emitter.on('session:save', saveSession);
  emitter.on('tab:context', ({ x, y, doc, group }) => contextMenu(x, y, [
    { label: 'Close', run: () => wb.closeDoc(doc.id, group) }, { label: 'Close Others', run: () => runCommand('file.closeOthers') }, { label: 'Close All', run: () => runCommand('file.closeAll') }, '-',
    { label: 'Clone to Other Group', run: () => { wb.showDoc(doc.id, group); wb.cloneToOther(); } }, { label: 'Move to Other Group', run: () => { if (wb.groups.length < 2) wb.createGroup(); wb.moveTab(doc.id, group, 1 - group); } }, '-',
    ...(doc.path ? [{ label: 'Copy Full Path', run: () => invoke('clipboard:write', doc.path) }, { label: 'Copy File Name', run: () => invoke('clipboard:write', basename(doc.path)) }, { label: 'Reveal in File Manager', run: () => invoke('shell:showItem', doc.path) }, { label: 'Open Containing Folder as Workspace', run: () => openFolder(dirname(doc.path)) }, '-'] : []),
    { label: 'Compare with Saved', run: () => runCommand('compare.withSaved') }, { label: 'Toggle Read-Only', run: () => runCommand('file.toggleReadOnly') },
  ]));
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => state.settings['workbench.theme'] === 'auto' && applyTheme());
}
function applyLayoutFlags() { const s = state.settings; document.body.classList.toggle('no-statusbar', !s['workbench.statusBar.visible']); }
async function updateRecent(kind, p) {
  const r = await invoke('store:get', 'recent'); const list = (r[kind] || []).filter((x) => !samePath(x, p)); list.unshift(p);
  r[kind] = list.slice(0, state.settings['files.recentLimit'] || 20); invoke('store:set', 'recent', r);
}
const watchOpenFiles = debounce(() => invoke('fs:watch', [...wb.docs.values()].filter((d) => d.path).map((d) => d.path)), 300);

// ---- autosave (optional, separate from hot exit)
const autoTimers = new Map();
function scheduleAutoSave(d) {
  if (state.settings['files.autoSave'] !== 'afterDelay' || !d.path || !d.dirty || d.store) return;
  clearTimeout(autoTimers.get(d.id)); autoTimers.set(d.id, setTimeout(() => d.dirty && wb.saveDoc(d), state.settings['files.autoSaveDelay'] || 1000));
}
addEventListener('blur', () => { if (state.settings['files.autoSave'] === 'onFocusChange') for (const d of wb.allTextDocs()) if (d.path && d.dirty && !d.store) wb.saveDoc(d); });

// ---- external changes (FR-F07, FR-F18 tail)
async function onDiskChange({ path, exists, mtime, size }) {
  const d = wb.findDocByPath(path); if (!d) return;
  if (!exists) { if (!d.deleted) { d.deleted = true; wb.renderAllTabs(); toast(`${d.displayName} was deleted on disk. Save to recreate it.`, 'err', { timeout: 6000 }); } return; }
  if (d.deleted) { d.deleted = false; wb.renderAllTabs(); }
  if (mtime === d.diskMtime && size === d.diskSize) return;
  if (d.kind !== 'text') { d.diskMtime = mtime; d.diskSize = size; emitter.emit('custom:refresh', d); return; }
  if (!d.dirty && (state.settings['files.autoReloadClean'] || d.tail)) {
    await wb.reloadDoc(d);
    if (d.tail) wb.groups.forEach((g) => { if (g.active === d.id) g.editor.revealLine(d.model.getLineCount()); });
    return;
  }
  d.diskMtime = mtime; d.diskSize = size;
  banner(`${d.displayName} changed on disk and you have unsaved changes.`, 'warn', [
    { label: 'Reload (discard mine)', run: () => wb.reloadDoc(d) },
    { label: 'Compare', run: () => { wb.showDoc(d.id); runCommand('compare.withSaved'); } },
    { label: 'Keep mine', run: () => {} },
  ], 'changed-' + d.id);
}
async function checkDiskChanges() {
  for (const d of wb.docs.values()) if (d.path) { const st = await invoke('fs:stat', d.path); onDiskChange({ path: d.path, ...st }); }
}

// ------------------------------------------------------------------ session + hot exit (FR-F05, FR-F06)
function sessionSnapshot() {
  const docRef = (d) => (d.kind === 'text' && (!d.path || d.dirty) ? { hot: d.id, path: d.path, title: d.title } : { path: d.path, kind: d.kind });
  return {
    folder: state.folder, orientation: document.getElementById('groups').className,
    groups: wb.groups.map((g) => ({ tabs: g.tabs.map((id) => wb.docs.get(id)).filter((d) => d && (d.path || d.kind === 'text') && !d.store && d.kind !== 'diff' && d.kind !== 'preview').map((d) => ({ ...docRef(d), view: g.viewStates.get(d.id) || (g.active === d.id && d.kind === 'text' ? g.editor.saveViewState() : null), language: d.language })), active: g.tabs.indexOf(g.active) })),
    focused: wb.groups.indexOf(wb.activeGroup()), blockSelect: state.blockSelect,
  };
}
async function saveSession() { await invoke('store:set', 'session', sessionSnapshot()); }
async function onBeforeClose() {
  const merges = [...wb.docs.values()].filter((x) => x.kind === 'merge' && x.dirty);
  if (merges.length) await invoke('app:closeHold'); // stop the 5 s forced close while the user decides
  for (const d of merges) {
    wb.showDoc(d.id);
    const b = await ask(`Save the merge result for ${d.title}?`, ['Save', "Don't Save", 'Cancel'], { type: 'warning', detail: 'Merge decisions are not kept after TextMason closes.', cancelId: 2 });
    if (b === 2 || (b === 0 && !(await d.save()))) return; // close cancelled; the window stays open
  }
  try { await wb.flushJournals(); await saveSession(); await invoke('hotexit:clearExcept', wb.allTextDocs().filter((d) => d.dirty).map((d) => d.id)); } catch (e) { console.error(e); }
  invoke('app:closeConfirmed');
}
async function restoreSession() {
  const s = await invoke('store:get', 'session'); const journals = await invoke('hotexit:list');
  const byId = new Map(journals.map((j) => [j.id, j])); const used = new Set();
  if (!state.settings['window.restoreSession']) { s.groups = []; }
  if (s.folder) { const st = await invoke('fs:stat', s.folder); if (st.exists) await openFolder(s.folder); }
  if (s.orientation) document.getElementById('groups').className = s.orientation;
  for (let gi = 0; gi < (s.groups || []).length; gi++) {
    const gs = s.groups[gi]; if (!gs.tabs.length) continue;
    if (gi === 1) wb.createGroup();
    let activeId = null;
    for (let ti = 0; ti < gs.tabs.length; ti++) {
      const t = gs.tabs[ti]; let doc = null;
      try {
        const j = t.hot ? byId.get(t.hot) : null;
        if (j) { used.add(j.id); doc = await restoreJournal(j); }
        else if (t.path) { const st = await invoke('fs:stat', t.path); if (st.exists) doc = await wb.openPath(t.path, t.kind && t.kind !== 'text' ? { asKind: t.kind === 'hex' ? 'hex' : null } : {}); }
      } catch (e) { console.warn('restore failed', t, e); }
      if (!doc) continue;
      const g = wb.groups[gi]; if (!g.tabs.includes(doc.id)) g.tabs.push(doc.id); if (t.view) g.viewStates.set(doc.id, t.view);
      if (ti === gs.active) activeId = doc.id;
    }
    const g = wb.groups[gi]; if (g?.tabs.length) wb.showDoc(activeId || g.tabs[0], gi, { focus: false });
  }
  for (const j of journals) if (!used.has(j.id)) { const doc = await restoreJournal(j); if (doc) wb.showDoc(doc.id, 0, { focus: false }); } // orphans: never lose text
  if (s.blockSelect) runCommand('edit.toggleBlockSelect');
  wb.focusGroup(Math.min(s.focused || 0, wb.groups.length - 1)); wb.activeEditor()?.focus();
}
async function restoreJournal(j) {
  let doc;
  if (j.path) {
    const st = await invoke('fs:stat', j.path);
    doc = st.exists ? await wb.openPath(j.path, { encoding: j.encoding }) : null;
    if (!doc) { doc = wb.newUntitled({ text: j.text, language: j.language, title: basename(j.path) }); doc.path = null; doc.pendingPath = j.path; }
    else {
      doc.model.pushEditOperations([], [{ range: doc.model.getFullModelRange(), text: j.text }], () => null);
      if (st.exists && (st.mtime !== j.diskMtime || st.size !== j.diskSize)) banner(`${basename(j.path)}: restored your unsaved changes, but the file also changed on disk since.`, 'warn', [{ label: 'Compare', run: () => { wb.showDoc(doc.id); runCommand('compare.withSaved'); } }], 'changed-' + doc.id);
    }
  } else doc = wb.newUntitled({ text: j.text, language: j.language, title: j.title });
  doc.encoding = j.encoding || doc.encoding; doc.eol = j.eol || doc.eol;
  await invoke('hotexit:remove', j.id); wb.journal(doc, true);
  return doc;
}

// ------------------------------------------------------------------ core commands
// BUG-012: language configuration (comment tokens, brackets) loads asynchronously on first use of a language;
// wait for it before running actions that depend on it, so they never silently do nothing.
const needsLanguage = /comment|indent|format|fold/i;
function editorCmd(id) { return async () => { const ed = wb.activeEditor(); if (!ed || !ed.getModel()) return; ed.focus(); if (needsLanguage.test(id)) await ensureLanguageLoaded(ed.getModel().getLanguageId()); ed.trigger('textmason', id, null); }; }
const loadedLanguages = new Set();
export async function ensureLanguageLoaded(lang) { if (loadedLanguages.has(lang)) return; try { await monaco.editor.colorize(' ', lang, {}); await new Promise((r) => setTimeout(r, 0)); } catch { /* unknown language */ } loadedLanguages.add(lang); }
function registerCoreCommands() {
  const R = (id, title, run, category = '') => registry.register(id, { title, run, category });
  registry.fallback = (id) => (/^(editor\.|actions\.|cursor|delete|tab$|outdent$|type$|undo$|redo$)/.test(id) ? { run: editorCmd(id) } : null);
  // Files
  R('file.new', 'New File', () => wb.showDoc(wb.newUntitled({ language: 'plaintext' }).id), 'File');
  R('file.open', 'Open File…', async () => { const ps = await invoke('dialog:open', { defaultPath: state.folder || undefined }); for (const p of ps) await openFileAt(p); }, 'File');
  R('file.openFolder', 'Open Folder…', async () => { const [p] = await invoke('dialog:open', { folder: true }); if (p) { await openFolder(p); revealView('explorer'); } }, 'File');
  R('file.closeFolder', 'Close Folder', () => { state.folder = null; emitter.emit('folder', null); updateTitle(); }, 'File');
  R('file.save', 'Save', async () => { const d = wb.activeDoc(); if (!d) return; if (d.pendingPath && !d.path) { d.path = d.pendingPath; } await wb.saveDoc(d); }, 'File');
  R('file.saveAs', 'Save As…', () => { const d = wb.activeDoc(); if (d) wb.saveDoc(d, { saveAs: true }); }, 'File');
  R('file.saveAll', 'Save All', async () => { for (const d of wb.allTextDocs()) if (d.dirty) await wb.saveDoc(d); }, 'File');
  R('file.close', 'Close Editor', () => { const g = wb.activeGroup(); if (g?.active) wb.closeDoc(g.active, wb.groups.indexOf(g)); }, 'File');
  R('file.closeAll', 'Close All Editors', async () => { for (let gi = wb.groups.length - 1; gi >= 0; gi--) for (const id of [...(wb.groups[gi]?.tabs || [])]) if (!(await wb.closeDoc(id, gi))) return; }, 'File');
  R('file.closeOthers', 'Close Other Editors', async () => { const g = wb.activeGroup(); const gi = wb.groups.indexOf(g); for (const id of g.tabs.filter((x) => x !== g.active)) if (!(await wb.closeDoc(id, gi))) return; }, 'File');
  R('file.reopenClosed', 'Reopen Closed Editor', () => { const p = wb.popClosed(); if (p) openFileAt(p); }, 'File');
  R('file.revert', 'Revert File', async () => { const d = wb.activeDoc(); if (d?.path && (await ask(`Revert ${d.displayName} to the saved version?`, ['Revert', 'Cancel'])) === 0) wb.reloadDoc(d); }, 'File');
  R('file.toggleReadOnly', 'Toggle Read-Only (editor)', () => { const d = wb.activeDoc(); if (d) { d.readOnly = !d.readOnly; emitter.emit('doc:readonly', d); emitter.emit('status'); } }, 'File');
  R('file.newFromTemplate', 'New File from Template…', async () => {
    const { dir, files } = await invoke('fs:templates');
    const pick = await quickPick([...files.map((f) => ({ label: basename(f), path: f })), { label: 'Open templates folder…', open: true }], { placeholder: 'Choose a document template' });
    if (!pick) return; if (pick.open) { openFolder(dir); revealView('explorer'); return; }
    const text = await invoke('fs:readText', pick.path); wb.showDoc(wb.newUntitled({ text, language: detectLanguage(pick.path, text.slice(0, 200)) }).id);
  }, 'File');
  R('file.clearRecent', 'Clear Recent Files', () => invoke('store:set', 'recent', { files: [], folders: [] }), 'File');
  R('file.openRecent', 'Open Recent…', async () => { const r = await invoke('store:get', 'recent'); const pick = await quickPick([{ label: 'Folders', separator: true }, ...r.folders.map((p) => ({ label: basename(p), description: p, path: p, folder: true })), { label: 'Files', separator: true }, ...r.files.map((p) => ({ label: basename(p), description: p, path: p }))], { placeholder: 'Open recent', matchOnDescription: true }); if (pick) pick.folder ? openFolder(pick.path) : openFileAt(pick.path); }, 'File');
  R('file.reopenWithEncoding', 'Reopen with Encoding…', async () => { const d = wb.activeDoc(); if (!d?.path) return; if (d.dirty && (await ask('Discard unsaved changes and reopen with a different encoding?', ['Reopen', 'Cancel'])) !== 0) return; const e = await pickEncoding('Reopen with encoding', d.encoding); if (!e) return; const nd = await wb.openPath(d.path, { encoding: e, force: true }); if (nd) { removeBanner('lossy-' + nd.id); wb.showDoc(nd.id); emitter.emit('status'); } }, 'File');
  R('file.saveWithEncoding', 'Save with Encoding…', async () => { const d = wb.activeDoc(); if (!d || d.kind !== 'text') return; const e = await pickEncoding('Save with encoding', d.encoding); if (!e) return; d.encoding = e; d.readOnly = false; d.lossless = true; emitter.emit('doc:readonly', d); await wb.saveDoc(d); emitter.emit('status'); }, 'File');
  R('file.changeEol', 'Change End of Line Sequence…', async () => { const d = wb.activeDoc(); if (!d || d.kind !== 'text') return; const p = await quickPick([['CRLF', 'Windows'], ['LF', 'Unix / macOS'], ['CR', 'Classic Mac']].map(([id, l]) => ({ label: id, description: l + (id === d.eol ? ' (current)' : ''), id })), { placeholder: 'Line endings used when saving' }); if (!p) return; d.eol = p.id; d.model.setEOL(p.id === 'CRLF' ? monaco.editor.EndOfLineSequence.CRLF : monaco.editor.EndOfLineSequence.LF); d.model.pushEditOperations([], [], () => null); d.savedAlt = -1; emitter.emit('doc:dirty', d); emitter.emit('status'); }, 'File');
  R('file.changeIndent', 'Change Indentation…', async () => { const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return; const p = await quickPick([{ label: 'Indent Using Spaces', s: true }, { label: 'Indent Using Tabs', s: false }, { label: 'Convert Indentation to Spaces', c: 'editor.action.indentationToSpaces' }, { label: 'Convert Indentation to Tabs', c: 'editor.action.indentationToTabs' }, { label: 'Detect Indentation from Content', c: 'editor.action.detectIndentation' }]); if (!p) return; if (p.c) return ed.trigger('textmason', p.c); const size = await quickPick([1, 2, 3, 4, 6, 8].map((n) => ({ label: String(n), n })), { placeholder: 'Tab size' }); if (size) m.updateOptions({ insertSpaces: p.s, tabSize: size.n, indentSize: size.n }); emitter.emit('status'); }, 'File');
  R('file.properties', 'File Properties', async () => { const d = wb.activeDoc(); if (!d) return; const st = d.path ? await invoke('fs:stat', d.path) : {}; infoDialog('File Properties', [`Name: ${d.displayName}`, `Path: ${d.path || '(unsaved)'}`, st.exists ? `Size on disk: ${st.size.toLocaleString()} bytes` : '', st.exists ? `Modified: ${new Date(st.mtime).toLocaleString()}` : '', st.ctime ? `Created: ${new Date(st.ctime).toLocaleString()}` : '', `Encoding: ${d.encoding}`, `Line endings: ${d.eol}`, `Language: ${d.language}`, `Read-only: ${d.readOnly ? 'yes' : 'no'}`].filter(Boolean).join('\n')); }, 'File');
  R('file.print', 'Print…', async () => { // FR-F14a
    const d = wb.activeDoc(); if (!d || d.kind !== 'text') return;
    const html = await monaco.editor.colorize(d.model.getValue(), d.language, { tabSize: 4 });
    const css = [...document.querySelectorAll('style')].map((s) => s.textContent).filter((t) => t.includes('.mtk')).join('\n');
    const lines = html.split('<br/>').map((l, i) => `<div class="l"><span class="n">${i + 1}</span>${l}</div>`).join('');
    invoke('win:print', `<!doctype html><meta charset="utf-8"><title>${d.displayName}</title><style>${css} body{font:10pt Consolas,Menlo,monospace;background:#fff;color:#000;margin:0} .l{white-space:pre-wrap;break-inside:avoid} .n{display:inline-block;width:4em;color:#999;text-align:right;margin-right:1em} @page{margin:14mm} header{font:9pt sans-serif;border-bottom:1px solid #ccc;margin-bottom:6pt;padding-bottom:3pt}</style><header>${d.path || d.displayName} — printed ${new Date().toLocaleString()}</header>${lines}`);
  }, 'File');
  // Edit
  R('edit.undo', 'Undo', editorCmd('undo'), 'Edit'); R('edit.redo', 'Redo', editorCmd('redo'), 'Edit');
  R('edit.selectAll', 'Select All', () => { const ed = wb.activeEditor(); if (ed?.getModel()) { ed.focus(); ed.setSelection(ed.getModel().getFullModelRange()); } else document.execCommand('selectAll'); }, 'Edit');
  R('edit.undoToSave', 'Undo to Last Save', () => { const d = wb.activeDoc(); if (!d?.model) return; let guard = 0; while (d.dirty && guard++ < 20000) { const v = d.model.getAlternativeVersionId(); d.model.undo(); if (d.model.getAlternativeVersionId() === v) break; } }, 'Edit');
  R('edit.duplicate', 'Duplicate Line or Selection', () => { const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return; const sels = ed.getSelections(); if (sels.every((s) => s.isEmpty())) return ed.trigger('textmason', 'editor.action.copyLinesDownAction'); ed.executeEdits('textmason', sels.map((s) => ({ range: new monaco.Range(s.endLineNumber, s.endColumn, s.endLineNumber, s.endColumn), text: m.getValueInRange(s) }))); }, 'Edit');
  R('edit.toggleBlockSelect', 'Toggle Block (Column) Select Mode', () => { state.blockSelect = !state.blockSelect; wb.groups.forEach((g) => g.editor.updateOptions({ columnSelection: state.blockSelect, ...(state.blockSelect ? { wordWrap: 'off', dragAndDrop: false } : { wordWrap: state.settings['editor.wordWrap'], dragAndDrop: true }) })); emitter.emit('status'); }, 'Edit');
  R('edit.toggleOvertype', 'Toggle Insert / Overtype', () => { state.overtype = !state.overtype; wb.groups.forEach((g) => { g.editor.updateOptions({ cursorStyle: state.overtype ? 'block' : state.settings['editor.cursorStyle'] }); }); emitter.emit('status'); }, 'Edit');
  R('edit.insertDateTime', 'Insert Date/Time', async () => { const now = new Date(); const p = await quickPick([now.toLocaleString(), now.toISOString(), now.toLocaleDateString(), now.toLocaleTimeString(), now.toISOString().slice(0, 10), String(Math.floor(now / 1000))].map((l) => ({ label: l })), { placeholder: 'Insert date/time format' }); if (p) insertText(p.label); }, 'Edit');
  R('edit.insertFile', 'Insert File Contents…', async () => { const [p] = await invoke('dialog:open', {}); if (!p) return; const t = await invoke('fs:readText', p); if (t != null) insertText(t); }, 'Edit');
  R('edit.insertChar', 'Insert Special Character…', async () => {
    const chars = '©®™°±×÷€£¥¢§¶•…–—‘’“”«»¿¡µπΩ∞≈≠≤≥√∑∆←↑→↓↔⇒✓✗★☆♠♣♥♦¼½¾¹²³ÀÁÂÄÅÆÇÈÉÊËÌÍÎÏÑÒÓÔÖØÙÚÛÜßàáâäåæçèéêëìíîïñòóôöøùúûüÿ';
    const p = await quickPick([...chars].map((c) => ({ label: c, description: 'U+' + c.codePointAt(0).toString(16).toUpperCase().padStart(4, '0') })), { placeholder: 'Pick a character, or type U+XXXX and press Enter', matchOnDescription: true, allowCustom: true });
    if (!p) return; if (p.custom) { const m = p.custom.match(/^(?:U\+)?([0-9a-f]{2,6})$/i); if (m) insertText(String.fromCodePoint(parseInt(m[1], 16))); else if (p.custom) insertText(p.custom); } else insertText(p.label);
  }, 'Edit');
  // View
  R('view.toggleSidebar', 'Toggle Side Bar', async () => { const hidden = !document.body.classList.contains('no-sidebar'); await saveSettings({ 'workbench.sideBar.visible': !hidden }); applyLayout(); }, 'View'); // BUG-011: apply after settings are saved
  R('view.togglePanel', 'Toggle Panel', async () => { const v = document.body.classList.toggle('no-panel'); await saveSettings({ 'workbench.panel.visible': !v }); }, 'View');
  R('view.toggleStatusBar', 'Toggle Status Bar', () => saveSettings({ 'workbench.statusBar.visible': !state.settings['workbench.statusBar.visible'] }), 'View');
  for (const [id, , title] of VIEWS) R('view.' + id, 'Show ' + title, () => revealView(id), 'View');
  R('view.split', 'Split Editor', () => wb.split(), 'View');
  R('view.unsplit', 'Join Editor Groups', () => wb.unsplit(), 'View');
  R('view.splitOrientation', 'Toggle Split Orientation', () => { const g = document.getElementById('groups'); g.className = g.className === 'column' ? 'row' : 'column'; wb.debouncedSaveSession(); }, 'View');
  R('view.clone', 'Clone Document to Other Group', () => wb.cloneToOther(), 'View');
  R('view.moveToOther', 'Move Document to Other Group', () => { const g = wb.activeGroup(); const gi = wb.groups.indexOf(g); if (!g.active) return; if (wb.groups.length < 2) wb.createGroup(); wb.moveTab(g.active, gi, gi === 0 ? 1 : 0); }, 'View');
  R('view.focusOther', 'Focus Other Group', () => { const o = wb.otherGroupIndex(); if (o >= 0) { wb.focusGroup(o); wb.activeEditor()?.focus(); } }, 'View');
  R('view.syncScroll', 'Toggle Synchronized Scrolling', () => { if (wb.groups.length < 2) wb.split(); wb.setSyncScroll(!state.syncScroll); toast(`Synchronized scrolling ${state.syncScroll ? 'on' : 'off'}`, 'info', { timeout: 1500 }); }, 'View');
  const toggleSetting = (key, a, b) => () => saveSettings({ [key]: state.settings[key] === a ? b : a });
  R('view.wordWrap', 'Toggle Word Wrap', toggleSetting('editor.wordWrap', 'on', 'off'), 'View');
  R('view.whitespace', 'Toggle Show Whitespace', toggleSetting('editor.renderWhitespace', 'all', 'none'), 'View');
  R('view.eol', 'Toggle Show End of Line', toggleSetting('editor.showEol', true, false), 'View');
  R('view.indentGuides', 'Toggle Indent Guides', toggleSetting('editor.guides.indentation', true, false), 'View');
  R('view.lineNumbers', 'Toggle Line Numbers', toggleSetting('editor.lineNumbers', 'on', 'off'), 'View');
  R('view.minimap', 'Toggle Document Map (Minimap)', toggleSetting('editor.minimap', true, false), 'View');
  R('view.rulers', 'Set Column Rulers…', async () => { const v = await inputBox({ placeholder: 'Columns separated by commas, e.g. 80, 120 (max 20)', value: (state.settings['editor.rulers'] || []).join(', ') }); if (v != null) saveSettings({ 'editor.rulers': v.split(/[,\s]+/).map(Number).filter((n) => n > 0).slice(0, 20) }); }, 'View');
  const zoom = (z) => { state.zoom = z; wb.groups.forEach((g) => g.editor.updateOptions({ fontSize: Math.max(6, (state.settings['editor.fontSize'] || 14) + z) })); emitter.emit('status'); };
  R('view.zoomIn', 'Zoom In', () => zoom(state.zoom + 1), 'View'); R('view.zoomOut', 'Zoom Out', () => zoom(state.zoom - 1), 'View'); R('view.zoomReset', 'Reset Zoom', () => zoom(0), 'View');
  R('view.fullscreen', 'Toggle Full Screen', () => invoke('win:fullscreen'), 'View');
  R('view.alwaysOnTop', 'Toggle Always on Top', async () => toast(`Always on top ${(await invoke('win:alwaysOnTop')) ? 'on' : 'off'}`, 'info', { timeout: 1500 }), 'View');
  R('view.tail', 'Toggle Follow (Tail) Mode', () => { const d = wb.activeDoc(); if (!d?.path) return; d.tail = !d.tail; if (d.tail) wb.activeEditor().revealLine(d.model.getLineCount()); toast(`Follow mode ${d.tail ? 'on — the view tracks the end of the file' : 'off'}`, 'info', { timeout: 2000 }); emitter.emit('status'); }, 'View');
  R('view.stats', 'Document Statistics', () => { const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return; const t = m.getValue(); const sel = ed.getSelections().map((s) => m.getValueInRange(s)).join(''); const words = (s) => (s.match(/[\p{L}\p{N}_'’-]+/gu) || []).length; infoDialog('Document Statistics', `Characters: ${t.length.toLocaleString()}\nCharacters (no spaces): ${t.replace(/\s/g, '').length.toLocaleString()}\nWords: ${words(t).toLocaleString()}\nLines: ${m.getLineCount().toLocaleString()}\nNon-blank lines: ${m.getLinesContent().filter((l) => l.trim()).length.toLocaleString()}${sel ? `\n\nSelection — characters: ${sel.length.toLocaleString()}, words: ${words(sel)}, lines: ${sel.split(/\r\n|\n/).length}` : ''}`); }, 'View');
  R('editor.foldAll', 'Fold All', editorCmd('editor.foldAll'), 'View'); R('editor.unfoldAll', 'Unfold All', editorCmd('editor.unfoldAll'), 'View');
  R('editor.fold', 'Fold', editorCmd('editor.fold'), 'View'); R('editor.unfold', 'Unfold', editorCmd('editor.unfold'), 'View');
  // Navigation
  R('nav.gotoLine', 'Go to Line/Column…', async () => { const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return emitter.emit('custom:gotoLine'); const v = await inputBox({ placeholder: `Line[:column] (1–${m.getLineCount()})`, value: '' }); if (!v) return; const [l, c] = v.split(/[:,\s]+/).map(Number); if (!l) return; pushNav(); const line = Math.min(Math.max(1, l), m.getLineCount()); ed.setPosition({ lineNumber: line, column: c || 1 }); ed.revealLineInCenter(line); ed.focus(); }, 'Go');
  R('nav.back', 'Navigate Back', () => goNav(nav.back, nav.fwd), 'Go'); R('nav.forward', 'Navigate Forward', () => goNav(nav.fwd, nav.back), 'Go');
  R('nav.lastEdit', 'Go to Last Edit Location', () => { const d = wb.activeDoc(); if (d?.lastEdit) { wb.activeEditor().setPosition(d.lastEdit); wb.activeEditor().revealPositionInCenter(d.lastEdit); } }, 'Go');
  emitter.on('doc:changed', (d, e) => { const c = e.changes[0]; if (c) d.lastEdit = { lineNumber: c.range.startLineNumber, column: c.range.startColumn }; });
  // Language
  R('lang.change', 'Change Language Mode…', async () => { const d = wb.activeDoc(); if (!d?.model) return; const p = await quickPick(languageItems(), { placeholder: 'Select language mode', matchOnDescription: true }); if (p) { monaco.editor.setModelLanguage(d.model, p.id); emitter.emit('status'); } }, 'Language');
  R('lang.define', 'Define Your Language (User Defined Languages)…', async () => wb.showDoc((await wb.openStoreDoc('languages')).id), 'Language');
  R('lang.reload', 'Reload User Languages', async () => toast(`Loaded ${await loadUserLanguages()} user language(s)`, 'ok'), 'Language');
  // Workbench
  R('workbench.openSettings', 'Settings…', () => settingsDialog(), 'Preferences');
  R('workbench.openSettingsJson', 'Open Settings (JSON)', async () => wb.showDoc((await wb.openStoreDoc('settings')).id), 'Preferences');
  R('workbench.snippets', 'Edit Snippets', async () => wb.showDoc((await wb.openStoreDoc('snippets')).id), 'Preferences');
  R('workbench.keybindingsJson', 'Open Keyboard Shortcuts (JSON)', async () => wb.showDoc((await wb.openStoreDoc('keybindings')).id), 'Preferences');
  R('workbench.theme', 'Color Theme…', async () => { const p = await quickPick([['textmason-dark', 'Ember Dark'], ['textmason-light', 'Ember Light'], ['textmason-hc', 'High Contrast'], ['auto', 'Follow OS']].map(([id, label]) => ({ label, id })), { placeholder: 'Select color theme' }); if (p) saveSettings({ 'workbench.theme': p.id }); }, 'Preferences');
  R('workbench.backup', 'Back Up Settings, Macros, Clips & Languages…', async () => { const f = await invoke('store:export'); if (f) toast('Backup saved to ' + f, 'ok'); }, 'Preferences');
  R('workbench.restore', 'Restore Settings Backup…', async () => { if (await invoke('store:import')) { toast('Backup restored — reloading', 'ok'); setTimeout(() => location.reload(), 800); } }, 'Preferences');
  R('workbench.nextTab', 'Next Document', () => { const g = wb.activeGroup(); const i = g.tabs.indexOf(g.active); if (g.tabs.length) wb.showDoc(g.tabs[(i + 1) % g.tabs.length]); }, 'View');
  R('workbench.prevTab', 'Previous Document', () => { const g = wb.activeGroup(); const i = g.tabs.indexOf(g.active); if (g.tabs.length) wb.showDoc(g.tabs[(i - 1 + g.tabs.length) % g.tabs.length]); }, 'View');
  R('workbench.switchDocument', 'Switch Document (MRU)…', () => wb.switchDocument(false), 'View');
  R('workbench.switchDocumentBack', 'Switch Document Back', () => wb.switchDocument(true), 'View');
  R('help.keymap', 'Keyboard Reference', () => infoDialog('Keyboard Reference', Object.entries(DEFAULT_KEYMAP).map(([c, k]) => `${k.padEnd(26)} ${registry.get(c.replace(/#\d+$/, ''))?.title || c.replace(/#\d+$/, '')}`).join('\n'), { mono: true }), 'Help');
  R('help.about', 'About TextMason', () => infoDialog('About TextMason', `TextMason ${state.info.version}\nShape Your Text. Your Way.\n${state.info.versions.runtime || `Electron ${state.info.versions.electron} · Chromium ${state.info.versions.chrome} · Node ${state.info.versions.node}`}\n\nAn original, clean-room editor combining capabilities commonly found in modern code editors and classic Windows text editors.\nEditor component: Monaco Editor (MIT).`), 'Help');
  R('help.notices', 'Third-Party Notices', async () => infoDialog('Third-Party Notices', await invoke('app:notices'), { mono: true }), 'Help');
  R('dev.reload', 'Developer: Reload Window', async () => { await wb.flushJournals(); await saveSession(); location.reload(); }, 'Developer');
}

export function insertText(text) {
  const ed = wb.activeEditor(); if (!ed?.getModel()) return;
  ed.executeEdits('textmason', ed.getSelections().map((s) => ({ range: s, text, forceMoveMarkers: true }))); ed.focus();
}
async function pickEncoding(placeholder, current) {
  const p = await quickPick(state.info.encodings.map(([id, label]) => ({ label, description: id + (id === current ? '  (current)' : ''), id })), { placeholder, matchOnDescription: true });
  return p?.id;
}
export { wb, isOverlayOpen };
