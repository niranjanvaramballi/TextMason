// Command palette, Quick Open, Go to Symbol, Keyboard Shortcuts editor (FR-V06, FR-K02).
import { registry, keybindings, displayKey, normalizeEvent, DEFAULT_KEYMAP } from '../commands.mjs';
import { quickPick, toast, infoDialog } from '../ui.mjs';
import { state, emitter } from '../state.mjs';
import { invoke, basename, relPath, el } from '../util.mjs';
import { outline } from '/core/outline.mjs';
import * as wb from '../workbench.mjs';

/** "Category: Title", without doubling a category the title already starts with ("Git: Pull"). */
export const commandLabel = (c) => (!c.category || c.title.startsWith(c.category + ': ') ? c.title : `${c.category}: ${c.title}`);

let fileCache = { folder: null, files: [], time: 0 };
async function listWorkspaceFiles() {
  if (!state.folder) return [];
  if (fileCache.folder === state.folder && Date.now() - fileCache.time < 30000) return fileCache.files;
  const exclude = new Set(state.settings['files.exclude'] || []); const out = []; const stack = [state.folder];
  while (stack.length && out.length < 50000) {
    const dir = stack.pop(); let entries; try { entries = await invoke('fs:list', dir); } catch { continue; }
    for (const e of entries) { if (exclude.has(e.name)) continue; if (e.isDir) stack.push(e.path); else out.push(e.path); }
  }
  fileCache = { folder: state.folder, files: out, time: Date.now() }; return out;
}
emitter.on('folder', () => { fileCache.time = 0; });

export function installPalette() {
  const R = (id, title, run, category = 'View') => registry.register(id, { title, run, category });
  R('workbench.commandPalette', 'Show All Commands', async () => {
    const ed = wb.activeEditor();
    const own = registry.list().filter((c) => c.title).map((c) => ({ label: commandLabel(c), keys: keybindings.keyFor(c.id) ? displayKey(keybindings.keyFor(c.id)) : '', id: c.id }));
    const ownIds = new Set(own.map((c) => c.id));
    const monacoActions = ed?.getModel() ? ed.getSupportedActions().filter((a) => !ownIds.has(a.id) && a.label).map((a) => ({ label: 'Editor: ' + a.label, keys: keybindings.keyFor(a.id) ? displayKey(keybindings.keyFor(a.id)) : '', id: a.id, monaco: a })) : [];
    const p = await quickPick([...own, ...monacoActions].sort((a, b) => a.label.localeCompare(b.label)), { placeholder: 'Type a command name' });
    if (!p) return;
    if (p.monaco) { ed.focus(); registry.run(p.id, undefined, { source: 'palette' }); } else registry.run(p.id, undefined, { source: 'palette' });
  }, 'View');
  R('workbench.quickOpen', 'Go to File…', async () => {
    const open = [...wb.docs.values()].filter((d) => d.path || d.title).map((d) => ({ label: d.displayName, description: d.path ? relPath(state.folder, d.path) : 'open', docId: d.id }));
    const files = (await listWorkspaceFiles()).map((p) => ({ label: basename(p), description: relPath(state.folder, p), path: p }));
    const seen = new Set(open.map((o) => o.description));
    const p = await quickPick(async (q) => {
      if (q.startsWith(':')) return [{ label: `Go to line ${q.slice(1)}`, line: q.slice(1) }];
      if (q.startsWith('>')) return [{ label: 'Run command…', cmd: true }];
      if (q.startsWith('@')) return [{ label: 'Go to symbol…', sym: true }];
      return [...(open.length ? [{ label: 'Open editors', separator: true }, ...open] : []), ...(files.length ? [{ label: 'Workspace files', separator: true }] : []), ...files.filter((f) => !seen.has(f.description))];
    }, { placeholder: state.folder ? 'Search files by name (prefix : for line, @ for symbol, > for commands)' : 'Open a folder to search its files; open editors listed below', matchOnDescription: true });
    if (!p) return;
    if (p.line) { const ed = wb.activeEditor(); const [l, c] = p.line.split(':').map(Number); if (ed?.getModel() && l) { ed.setPosition({ lineNumber: l, column: c || 1 }); ed.revealLineInCenter(l); ed.focus(); } return; }
    if (p.cmd) return registry.run('workbench.commandPalette');
    if (p.sym) return registry.run('nav.gotoSymbol');
    if (p.docId) { const gi = wb.groups.findIndex((g) => g.tabs.includes(p.docId)); wb.showDoc(p.docId, gi >= 0 ? gi : undefined); }
    else if (p.path) wb.openAndShow(p.path);
  });
  R('nav.gotoSymbol', 'Go to Symbol in File…', async () => {
    const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
    const syms = outline(m.getValue(), m.getLanguageId());
    if (!syms.length) {
      // Monaco's own outline needs the editor focused; a hidden editor (hex view) or an unfocused window cannot take focus
      ed.focus(); if (!ed.hasTextFocus()) return toast('No symbols found in this file.', 'info');
      try { return await ed.getAction('editor.action.quickOutline')?.run(); } catch { return toast('No symbols found in this file.', 'info'); }
    }
    const p = await quickPick(syms.map((s) => ({ label: s.name, description: `${s.kind} · line ${s.line}`, s })), { placeholder: 'Go to symbol' });
    if (p) { ed.setPosition({ lineNumber: p.s.line, column: 1 }); ed.revealLineInCenter(p.s.line); ed.focus(); }
  }, 'Go');
  R('workbench.keybindings', 'Keyboard Shortcuts', async () => {
    const items = registry.list().filter((c) => c.title).map((c) => ({ label: commandLabel(c), description: c.id, keys: (keybindings.byCommand.get(c.id) || []).map(displayKey).join('  ') || '', id: c.id }));
    const conflicts = keybindings.conflicts();
    const p = await quickPick([{ label: '⟶ Open keybindings.json', json: true }, { label: '⟶ Show conflicts' + (conflicts.length ? ` (${conflicts.length})` : ' (none)'), conf: true }, ...items.sort((a, b) => a.label.localeCompare(b.label))], { placeholder: 'Pick a command to change its shortcut', matchOnDescription: true });
    if (!p) return;
    if (p.json) return registry.run('workbench.keybindingsJson');
    if (p.conf) return infoDialog('Keybinding conflicts', conflicts.map(([k, a, b]) => `${k}: ${a} vs ${b}`).join('\n') || 'No conflicts in the default keymap.', { mono: true });
    const key = await captureKey(p.label); if (!key) return;
    const clash = keybindings.map.get(keybindings.canon(key));
    const kb = await invoke('store:get', 'keybindings'); const list = Array.isArray(kb) ? kb : [];
    for (const old of keybindings.byCommand.get(p.id) || []) if (DEFAULT_KEYMAP[p.id] && keybindings.canon(DEFAULT_KEYMAP[p.id]) === old) list.push({ key: old, command: '-' + p.id });
    list.push({ key, command: p.id });
    await invoke('store:set', 'keybindings', list); keybindings.load(list); emitter.emit('store:changed', 'keybindings', list);
    toast(`${key} → ${p.label}${clash && clash !== p.id ? ` (replaces ${clash})` : ''}`, 'ok', { timeout: 5000 });
  }, 'Preferences');
}

function captureKey(label) {
  return new Promise((resolve) => {
    const keys = []; let timer;
    const box = el('div', { class: 'dialog', tabindex: '-1' }, el('h2', {}, 'Press the new shortcut'), el('div', { class: 'pad muted' }, label), el('div', { class: 'pad', style: { fontSize: '20px', textAlign: 'center' } }, '…'), el('div', { class: 'pad muted small' }, 'Chords are supported (press two combinations in a row). Escape cancels.'));
    const overlay = el('div', { class: 'overlay' }, box); document.getElementById('overlay-host').append(overlay);
    const done = (v) => { overlay.remove(); removeEventListener('keydown', h, true); resolve(v); };
    const h = (e) => { e.preventDefault(); e.stopPropagation(); if (e.key === 'Escape') return done(null); const k = normalizeEvent(e); if (!k) return; keys.push(k); box.children[2].textContent = keys.map(displayKey).join(' '); clearTimeout(timer); if (keys.length >= 2) return setTimeout(() => done(keys.join(' ')), 300); timer = setTimeout(() => done(keys.join(' ')), 900); };
    addEventListener('keydown', h, true); box.focus();
  });
}
