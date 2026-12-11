// Side bar views: Explorer (FR-F04), Outline/Function List (FR-V05), Clip Library (FR-M03), Macros & Tools.
import { el, icon, invoke, basename, dirname, joinPath, samePath, debounce } from '../util.mjs';
import { inputBox, quickPick, toast, ask, contextMenu } from '../ui.mjs';
import { state, emitter } from '../state.mjs';
import { registry } from '../commands.mjs';
import { outline } from '/core/outline.mjs';
import { describeStep } from '/core/macro.mjs';
import * as wb from '../workbench.mjs';
import { getLastMacro, play, setLastMacro, selectedLines, registerSavedMacros } from './keyboard.mjs';

const views = new Map();
export function registerView(id, title, render, actions = () => []) { views.set(id, { title, render, actions }); }
let current = null;
export function showView(id) {
  const v = views.get(id); if (!v) return; current = id;
  const title = document.getElementById('sidebar-title'); title.innerHTML = '';
  title.append(el('span', { class: 't' }, v.title));
  for (const a of v.actions()) title.append(el('button', { class: 'icon-btn', title: a.title, 'aria-label': a.title, html: icon(a.icon, 'sm'), onclick: a.run }));
  const body = document.getElementById('sidebar-body'); body.innerHTML = ''; v.render(body);
}
export const refreshView = (id) => { if (current === id && !document.body.classList.contains('no-sidebar')) showView(id); };

export function installSidebar() {
  installExplorer(); installOutline(); installClips(); installMacrosView();
}

// ------------------------------------------------------------------ Explorer
const expanded = new Set();
let selectedPath = null;
function installExplorer() {
  registerView('explorer', 'Explorer', renderExplorer, () => state.folder ? [
    { icon: 'newfile', title: 'New File', run: () => newEntry(false) }, { icon: 'newfolder', title: 'New Folder', run: () => newEntry(true) },
    { icon: 'refresh', title: 'Refresh', run: () => refreshView('explorer') }, { icon: 'collapse', title: 'Collapse All', run: () => { expanded.clear(); refreshView('explorer'); } },
  ] : []);
  emitter.on('folder', () => { expanded.clear(); refreshView('explorer'); if (state.folder) registry.run('java.reindex', { silent: true }); });
  const refreshOpen = debounce(() => { const sec = document.getElementById('open-editors'); if (sec) renderOpenEditors(sec); }, 50);
  for (const ev of ['active', 'doc:dirty', 'doc:closed', 'doc:saved']) emitter.on(ev, refreshOpen);
  registry.register('explorer.revealPath', { title: 'Reveal Folder in Explorer', category: 'File', run: (a) => { // used by breadcrumbs
    const target = a?.path; if (!target || !state.folder || !target.toLowerCase().startsWith(state.folder.toLowerCase())) return;
    let p = target; while (p.length >= state.folder.length) { expanded.add(p); const up = dirname(p); if (up === p) break; p = up; }
    selectedPath = target; import('../app.mjs').then((m) => m.revealView('explorer')); refreshView('explorer');
  } });
  registry.register('explorer.reveal', { title: 'Reveal Active File in Explorer', category: 'File', run: () => { const d = wb.activeDoc(); if (!d?.path || !state.folder) return; let p = dirname(d.path); while (p.length >= state.folder.length) { expanded.add(p); const up = dirname(p); if (up === p) break; p = up; } selectedPath = d.path; import('../app.mjs').then((a) => a.revealView('explorer')); refreshView('explorer'); } });
}
function renderOpenEditors(sec) {
  sec.innerHTML = '';
  const list = [...wb.docs.values()];
  sec.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, `Open Editors (${list.length})`), el('button', { class: 'icon-btn', title: 'Save All', html: icon('files', 'sm'), onclick: () => registry.run('file.saveAll') })));
  for (const d of list) {
    const active = wb.activeDoc() === d;
    sec.append(el('div', { class: 'row-item' + (active ? ' selected' : ''), style: { paddingLeft: '18px' }, title: d.path || d.title, onclick: () => { const gi = wb.groups.findIndex((g) => g.tabs.includes(d.id)); wb.showDoc(d.id, gi >= 0 ? gi : undefined); } },
      el('span', { class: 'label' }, (d.dirty ? '● ' : '') + d.displayName), d.path ? el('span', { class: 'desc' }, basename(dirname(d.path))) : null,
      el('button', { class: 'icon-btn', title: 'Close', html: icon('close', 'sm'), onclick: (e) => { e.stopPropagation(); const gi = wb.groups.findIndex((g) => g.tabs.includes(d.id)); wb.closeDoc(d.id, gi); } })));
  }
}
async function renderExplorer(body) {
  const open = el('div', { id: 'open-editors' }); body.append(open); renderOpenEditors(open);
  if (!state.folder) {
    body.append(el('div', { class: 'pad muted' }, 'No folder opened.'), el('div', { class: 'btn-row' }, el('button', { class: 'btn primary', onclick: () => registry.run('file.openFolder') }, 'Open Folder'), el('button', { class: 'btn', onclick: () => registry.run('file.openRecent') }, 'Recent…')));
    return;
  }
  const tree = el('div', { role: 'tree', 'aria-label': 'Files' });
  body.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, basename(state.folder))), tree);
  await renderDir(tree, state.folder, 0);
}
async function renderDir(container, dir, depth) {
  let entries; try { entries = await invoke('fs:list', dir); } catch (e) { container.append(el('div', { class: 'pad muted small' }, e.message)); return; }
  const exclude = new Set(state.settings['files.exclude'] || []);
  for (const e of entries) {
    if (exclude.has(e.name)) continue;
    const isOpen = expanded.has(e.path);
    const row = el('div', { class: 'row-item' + (samePath(selectedPath, e.path) ? ' selected' : ''), role: 'treeitem', 'aria-expanded': e.isDir ? String(isOpen) : null, style: { paddingLeft: 6 + depth * 12 + 'px' }, title: e.path },
      el('span', { class: 'twisty' }, e.isDir ? (isOpen ? '▾' : '▸') : ''), el('span', { class: 'label' }, e.name));
    const kids = el('div');
    row.addEventListener('click', async () => {
      selectedPath = e.path; container.querySelectorAll('.row-item.selected').forEach((n) => n.classList.remove('selected')); row.classList.add('selected');
      if (e.isDir) { if (expanded.has(e.path)) { expanded.delete(e.path); kids.innerHTML = ''; row.firstChild.textContent = '▸'; } else { expanded.add(e.path); row.firstChild.textContent = '▾'; await renderDir(kids, e.path, depth + 1); } }
      else wb.openAndShow(e.path, { focus: false });
    });
    row.addEventListener('dblclick', () => { if (!e.isDir) wb.activeEditor()?.focus(); });
    row.addEventListener('contextmenu', (ev) => { ev.preventDefault(); entryMenu(ev, e); });
    container.append(row, kids);
    if (e.isDir && isOpen) await renderDir(kids, e.path, depth + 1);
  }
}
function entryMenu(ev, e) {
  const dir = e.isDir ? e.path : dirname(e.path);
  contextMenu(ev.clientX, ev.clientY, [
    ...(!e.isDir ? [{ label: 'Open', run: () => wb.openAndShow(e.path) }, { label: 'Open to the Side', run: async () => { if (wb.groups.length < 2) wb.createGroup(); wb.openAndShow(e.path, { group: 1 }); } }, { label: 'Open in Hex View', run: () => wb.openPath(e.path, { asKind: 'hex' }).then((d) => d && wb.showDoc(d.id)) }, '-'] : []),
    { label: 'New File…', run: () => newEntry(false, dir) }, { label: 'New Folder…', run: () => newEntry(true, dir) }, '-',
    { label: 'Find in Folder…', run: () => registry.run('search.findInFiles', { folder: dir }) }, { label: 'Open Terminal Here', run: () => registry.run('terminal.new', { cwd: dir }) }, { label: 'Open in External Terminal', run: () => invoke('term:external', dir) }, '-',
    { label: 'Rename…', run: async () => { const n = await inputBox({ placeholder: 'New name', value: e.name }); if (!n || n === e.name) return; const to = joinPath(dirname(e.path), n); try { await invoke('fs:rename', e.path, to); const d = wb.findDocByPath(e.path); if (d) { d.path = to; wb.renderAllTabs(); } refreshView('explorer'); } catch (err) { toast(err.message, 'err'); } } },
    { label: 'Delete (to Recycle Bin)', run: async () => { if ((await ask(`Move "${e.name}" to the Recycle Bin / Trash?`, ['Move to Trash', 'Cancel'], { type: 'warning' })) !== 0) return; try { await invoke('fs:trash', e.path); refreshView('explorer'); } catch (err) { toast(err.message, 'err'); } } }, '-',
    { label: 'Copy Path', run: () => invoke('clipboard:write', e.path) }, { label: 'Reveal in File Manager', run: () => invoke('shell:showItem', e.path) },
  ]);
}
async function newEntry(isDir, base) {
  const dir = base || (selectedPath ? (expanded.has(selectedPath) ? selectedPath : dirname(selectedPath)) : state.folder);
  const name = await inputBox({ placeholder: `${isDir ? 'Folder' : 'File'} name in ${basename(dir)}` }); if (!name) return;
  const p = joinPath(dir, name);
  try { if (isDir) await invoke('fs:mkdir', p); else { await invoke('fs:mkdir', dirname(p)); await invoke('fs:createFile', p); } expanded.add(dir); refreshView('explorer'); if (!isDir) wb.openAndShow(p); } catch (e) { toast(e.message, 'err'); }
}

// ------------------------------------------------------------------ Outline / function list
function installOutline() {
  let filter = '';
  registerView('outline', 'Outline / Function List', (body) => {
    const d = wb.activeDoc(); const m = d?.model;
    const input = el('input', { class: 'input', placeholder: 'Filter symbols', value: filter, 'aria-label': 'Filter symbols' });
    body.append(el('div', { class: 'field', style: { marginTop: '6px' } }, input));
    const list = el('div'); body.append(list);
    if (!m) { list.append(el('div', { class: 'pad muted' }, 'No document.')); return; }
    const syms = outline(m.getValue(), m.getLanguageId());
    const render = () => {
      list.innerHTML = '';
      const f = filter.toLowerCase(); const shown = syms.filter((s) => !f || s.name.toLowerCase().includes(f));
      if (!shown.length) list.append(el('div', { class: 'pad muted small' }, syms.length ? 'No matches.' : `No symbol rules for “${m.getLanguageId()}”. Try Go to Symbol (Ctrl+K O).`));
      for (const s of shown) list.append(el('div', { class: 'row-item', style: { paddingLeft: 10 + Math.min(s.indent, 24) * 0.6 + 'px' }, onclick: () => { const ed = wb.activeEditor(); import('../app.mjs').then((a) => a.pushNav()); ed.setPosition({ lineNumber: s.line, column: 1 }); ed.revealLineInCenter(s.line); ed.focus(); } }, el('span', { class: 'label' }, s.name), el('span', { class: 'desc' }, `${s.kind} · ${s.line}`)));
    };
    input.addEventListener('input', () => { filter = input.value; render(); }); render();
  }, () => [{ icon: 'refresh', title: 'Refresh', run: () => refreshView('outline') }]);
  const refresh = debounce(() => refreshView('outline'), 600);
  emitter.on('active', refresh); emitter.on('doc:changed', (d) => { if (d === wb.activeDoc()) refresh(); });
}

// ------------------------------------------------------------------ Clip library
export function insertClip(text) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  const sels = ed.getSelections(); ed.focus();
  const edits = sels.map((s) => { const sel = m.getValueInRange(s); return { range: s, text: text.replace(/\$SEL\$/g, sel).replace(/\$CARET\$/g, '') }; });
  m.pushStackElement(); ed.executeEdits('textmason-clip', edits);
  const caretIdx = text.replace(/\$SEL\$/g, m.getValueInRange(sels[0])).indexOf('$CARET$');
  if (caretIdx >= 0 && sels.length === 1) { const start = m.getOffsetAt(sels[0].getStartPosition()); const pos = m.getPositionAt(start + caretIdx); ed.setPosition(pos); }
  m.pushStackElement();
}
function installClips() {
  let filter = ''; const collapsed = new Set();
  registerView('clips', 'Clip Library', async (body) => {
    const store = await invoke('store:get', 'clips');
    const input = el('input', { class: 'input', placeholder: 'Filter clips', value: filter });
    body.append(el('div', { class: 'field', style: { marginTop: '6px' } }, input)); const list = el('div'); body.append(list);
    const render = () => {
      list.innerHTML = ''; const f = filter.toLowerCase();
      for (const [gi, g] of store.groups.entries()) {
        const clips = g.clips.filter((c) => !f || c.name.toLowerCase().includes(f) || c.text.toLowerCase().includes(f));
        if (f && !clips.length) continue;
        const isCol = collapsed.has(g.name) && !f;
        list.append(el('div', { class: 'section-h', onclick: () => { isCol ? collapsed.delete(g.name) : collapsed.add(g.name); render(); }, oncontextmenu: (e) => { e.preventDefault(); contextMenu(e.clientX, e.clientY, [{ label: 'Rename Group…', run: async () => { const n = await inputBox({ value: g.name }); if (n) { g.name = n; save(); } } }, { label: 'Delete Group', run: async () => { if ((await ask(`Delete clip group "${g.name}"?`, ['Delete', 'Cancel'])) === 0) { store.groups.splice(gi, 1); save(); } } }]); } }, el('span', {}, isCol ? '▸' : '▾'), el('span', { class: 't' }, g.name), el('span', { class: 'badge' }, String(g.clips.length))));
        if (isCol) continue;
        for (const c of clips) {
          const row = el('div', { class: 'row-item', style: { paddingLeft: '22px' }, title: c.text + '\n\nDouble-click to insert. $SEL$ wraps the selection.' }, el('span', { class: 'label' }, c.name));
          row.addEventListener('dblclick', () => insertClip(c.text));
          row.addEventListener('keydown', (e) => { if (e.key === 'Enter') insertClip(c.text); }); row.tabIndex = 0;
          row.addEventListener('contextmenu', (e) => { e.preventDefault(); contextMenu(e.clientX, e.clientY, [{ label: 'Insert', run: () => insertClip(c.text) }, { label: 'Copy to Clipboard', run: () => invoke('clipboard:write', c.text) }, { label: 'Rename…', run: async () => { const n = await inputBox({ value: c.name }); if (n) { c.name = n; save(); } } }, { label: 'Edit Text (JSON)', run: () => registry.run('clips.editJson') }, { label: 'Delete', run: () => { g.clips.splice(g.clips.indexOf(c), 1); save(); } }]); });
          list.append(row);
        }
      }
    };
    const save = async () => { await invoke('store:set', 'clips', store); render(); };
    input.addEventListener('input', () => { filter = input.value; render(); }); render();
  }, () => [{ icon: 'plus', title: 'Add Selection as Clip', run: () => registry.run('clips.addSelection') }, { icon: 'edit', title: 'Edit Clip Library (JSON)', run: () => registry.run('clips.editJson') }]);
  registry.register('clips.addSelection', { title: 'Add Selection to Clip Library…', category: 'Clips', run: async () => {
    const ed = wb.activeEditor(); const m = ed?.getModel(); const text = m ? ed.getSelections().map((s) => m.getValueInRange(s)).join(m.getEOL()) : '';
    if (!text) return toast('Select some text first.', 'err');
    const store = await invoke('store:get', 'clips');
    const g = await quickPick([...store.groups.map((x) => ({ label: x.name, g: x })), { label: '+ New group…', create: true }], { placeholder: 'Add to which clip group?' }); if (!g) return;
    let group = g.g; if (g.create) { const n = await inputBox({ placeholder: 'Group name' }); if (!n) return; group = { name: n, clips: [] }; store.groups.push(group); }
    const name = await inputBox({ placeholder: 'Clip name', value: text.split(/\r?\n/)[0].slice(0, 40) }); if (!name) return;
    group.clips.push({ name, text }); await invoke('store:set', 'clips', store); refreshView('clips'); toast(`Added clip “${name}”`, 'ok');
  } });
  registry.register('clips.editJson', { title: 'Edit Clip Library (JSON)', category: 'Clips', run: async () => wb.showDoc((await wb.openStoreDoc('clips')).id) });
  registry.register('clips.insert', { title: 'Insert Clip…', category: 'Clips', run: async () => { const store = await invoke('store:get', 'clips'); const p = await quickPick(store.groups.flatMap((g) => g.clips.map((c) => ({ label: c.name, description: g.name, c }))), { placeholder: 'Insert clip', matchOnDescription: true }); if (p) insertClip(p.c.text); } });
  emitter.on('store:reload:clips', () => refreshView('clips'));
}

// ------------------------------------------------------------------ Macros & tools view
function installMacrosView() {
  registerView('macros', 'Macros & Tools', async (body) => {
    const last = getLastMacro();
    body.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, 'Recorder')));
    body.append(el('div', { class: 'btn-row' },
      el('button', { class: 'btn' + (state.recording ? ' primary' : ''), onclick: () => registry.run('macro.toggleRecording') }, state.recording ? '■ Stop recording' : '● Record'),
      el('button', { class: 'btn', disabled: !last.length, onclick: () => registry.run('macro.play') }, '▶ Play'),
      el('button', { class: 'btn', disabled: !last.length, onclick: () => registry.run('macro.playToEnd') }, '▶▶ To end of file'), el('button', { class: 'btn', disabled: !last.length, title: 'Play once on each selected line', onclick: () => registry.run('macro.playOnSelection') }, '▶ Selected lines'),
      el('button', { class: 'btn', disabled: !last.length, onclick: () => registry.run('macro.save') }, 'Save…')));
    body.append(el('div', { class: 'pad muted small mono', style: { maxHeight: '140px', overflow: 'auto', paddingTop: 0 } }, last.length ? last.map((s, i) => `${i + 1}. ${describeStep(s)}`).join('\n') : 'No recorded macro. Ctrl+Shift+R starts and stops recording; Ctrl+Shift+M plays.'));
    const { macros = [] } = await invoke('store:get', 'macros');
    body.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, `Saved macros (${macros.length})`), el('button', { class: 'icon-btn', title: 'Edit macros (JSON)', html: icon('edit', 'sm'), onclick: () => registry.run('macro.edit') })));
    // FR-TP-003: saved macros grouped, with rename / move / delete
    // edits re-read the store, so they never act on a stale list; a macro is identified by name and creation time
    const same = (a, b) => a.name === b.name && a.created === b.created;
    const saveMacros = async (fn) => { const st = await invoke('store:get', 'macros'); const next = fn(st.macros || []); if (!next) return; st.macros = next; await invoke('store:set', 'macros', st); registerSavedMacros(st); refreshView('macros'); };
    const groups = [...new Set(macros.map((m) => m.group || 'General'))].sort();
    for (const gname of groups) {
      if (groups.length > 1) body.append(el('div', { class: 'section-h sub', style: { paddingLeft: '10px' } }, el('span', { class: 't' }, gname)));
      for (const m of macros.filter((x) => (x.group || 'General') === gname)) {
        const menu = (e) => { e.preventDefault(); contextMenu(e.clientX, e.clientY, [
          { label: 'Play', run: () => play(m.steps, { times: 1 }) }, { label: 'Play on Each Selected Line', run: () => play(m.steps, { lines: selectedLines() }) }, { label: 'Play to End of File', run: () => play(m.steps, { untilEnd: true }) },
          { label: 'Load as Current Macro', run: () => { setLastMacro(m.steps); refreshView('macros'); } }, '-',
          { label: 'Rename…', run: async () => { const name = (await inputBox({ placeholder: 'New name', value: m.name }))?.trim(); if (!name || name === m.name) return; await saveMacros((list) => { if (list.some((x) => x.name === name)) { toast(`A macro named "${name}" already exists.`, 'err'); return null; } return list.map((x) => (same(x, m) ? { ...x, name } : x)); }); } },
          { label: 'Move to Group…', run: async () => { const g = (await inputBox({ placeholder: 'Group name (empty for General)', value: m.group || '' }))?.trim(); if (g == null) return; await saveMacros((list) => list.map((x) => (same(x, m) ? { ...x, group: g || undefined } : x))); } },
          { label: 'Assign Shortcut…', run: () => registry.run('workbench.keybindings') },
          { label: 'Delete', run: () => saveMacros((list) => list.filter((x) => !same(x, m))) }]); };
        body.append(el('div', { class: 'row-item', style: { paddingLeft: groups.length > 1 ? '22px' : '14px' }, tabindex: 0, title: 'Click to play · right-click for more', onclick: () => play(m.steps, { times: 1 }), oncontextmenu: menu, onkeydown: (e) => { if (e.key === 'Enter') play(m.steps, { times: 1 }); if (e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10')) { const r = e.currentTarget.getBoundingClientRect(); menu({ preventDefault() {}, clientX: r.left + 20, clientY: r.bottom }); } } },
          el('span', { class: 'label' }, '▶ ' + m.name), el('span', { class: 'desc' }, `${m.steps.length} steps`)));
      }
    }
    const { tools = [] } = await invoke('store:get', 'tools');
    body.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, `User tools (${tools.length})`), el('button', { class: 'icon-btn', title: 'Configure tools (JSON)', html: icon('edit', 'sm'), onclick: () => registry.run('tools.configure') })));
    tools.forEach((t, i) => body.append(el('div', { class: 'row-item', style: { paddingLeft: '14px' }, title: t.command, onclick: () => registry.run('tools.runById', t.id) }, el('span', { class: 'label' }, t.name), el('span', { class: 'desc' }, i < 4 ? `Ctrl+${i + 1}` : t.action))));
    body.append(el('div', { class: 'btn-row' }, el('button', { class: 'btn', onclick: () => registry.run('tools.filterAdhoc') }, 'Run selection through command…')));
  }, () => []);
  emitter.on('macros', () => refreshView('macros')); emitter.on('status', debounce(() => refreshView('macros'), 100));
  emitter.on('store:reload:tools', () => refreshView('macros')); emitter.on('store:reload:macros', () => refreshView('macros'));
}
