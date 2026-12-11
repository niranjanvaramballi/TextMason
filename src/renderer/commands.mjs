// CommandRegistry + keybinding service (spec §7 decision 3, FR-K02, FR-ED20).
// Menus, keybindings, command palette and macro playback all dispatch through run().

const commands = new Map();
const listeners = new Set();
export const registry = {
  register(id, def) { commands.set(id, typeof def === 'function' ? { run: def } : def); },
  unregister: (id) => commands.delete(id),
  has: (id) => commands.has(id),
  get: (id) => commands.get(id),
  list: () => [...commands.entries()].map(([id, c]) => ({ id, ...c })),
  onRun(fn) { listeners.add(fn); return () => listeners.delete(fn); },
  async run(id, args, { source = 'api' } = {}) {
    let c = commands.get(id);
    if (!c && registry.fallback) c = registry.fallback(id);
    if (!c) { console.warn('Unknown command', id); return; }
    for (const l of listeners) l(id, args, source);
    return c.run(args);
  },
  fallback: null,
};

// Default keymap. Keys use "Ctrl", "Shift", "Alt", "Meta" + key; chords are space separated.
// Ctrl+Alt+<letter> is deliberately avoided (it is AltGr on many European layouts).
export const DEFAULT_KEYMAP = {
  'file.new': 'Ctrl+N', 'file.open': 'Ctrl+O', 'file.openFolder': 'Ctrl+K Ctrl+O', 'file.save': 'Ctrl+S', 'file.saveAs': 'Ctrl+Shift+S', 'file.saveAll': 'Ctrl+K S',
  'file.close': 'Ctrl+W', 'file.closeAll': 'Ctrl+K Ctrl+W', 'file.reopenClosed': 'Ctrl+Shift+T', 'file.newFromTemplate': 'Ctrl+K N',
  'workbench.commandPalette': 'Ctrl+Shift+P', 'workbench.commandPalette#2': 'F1', 'workbench.quickOpen': 'Ctrl+P', 'workbench.switchDocument': 'Ctrl+Tab', 'workbench.switchDocumentBack': 'Ctrl+Shift+Tab',
  'workbench.nextTab': 'Ctrl+PageDown', 'workbench.prevTab': 'Ctrl+PageUp', 'workbench.openSettings': 'Ctrl+,', 'workbench.keybindings': 'Ctrl+K Ctrl+S',
  'view.toggleSidebar': 'Ctrl+B', 'view.togglePanel': 'Ctrl+J', 'terminal.toggle': 'Ctrl+`', 'view.split': 'Ctrl+\\', 'view.focusOther': 'Ctrl+K Ctrl+Right', 'view.clone': 'Ctrl+K V', 'view.syncScroll': 'Ctrl+K Y',
  'view.explorer': 'Ctrl+Shift+E', 'view.outline': 'Ctrl+Shift+O', 'view.clips': 'Ctrl+K L', 'view.wordWrap': 'Alt+Z',
  'view.zoomIn': 'Ctrl+=', 'view.zoomIn#2': 'Ctrl+Shift+=', 'view.zoomOut': 'Ctrl+-', 'view.zoomReset': 'Ctrl+0', 'view.hex': 'Ctrl+K H', 'view.preview': 'Ctrl+K P', 'view.stats': 'Ctrl+K I',
  'search.findInFiles': 'Ctrl+Shift+F', 'search.replaceInFiles': 'Ctrl+Shift+H', 'search.advanced': 'Ctrl+K F', 'nav.gotoLine': 'Ctrl+G', 'nav.gotoSymbol': 'Ctrl+K O', 'nav.back': 'Alt+Left', 'nav.forward': 'Alt+Right', 'nav.lastEdit': 'Ctrl+K Ctrl+Q',
  'edit.undo': 'Ctrl+Z', 'edit.redo': 'Ctrl+Y', 'edit.redo#2': 'Ctrl+Shift+Z', 'edit.duplicate': 'Ctrl+Shift+D', 'edit.pasteFromHistory': 'Ctrl+Shift+V', 'edit.toggleBlockSelect': 'Alt+Shift+B', 'edit.toggleOvertype': 'Insert',
  'edit.transposeChars': 'Ctrl+T', 'edit.transposeWords': 'Ctrl+K Ctrl+T', 'edit.transposeLines': 'Ctrl+K Ctrl+L', 'text.reflowParagraph': 'Ctrl+K Ctrl+P',
  'edit.columnEditor': 'Alt+C', 'edit.insertDateTime': 'Ctrl+K T',
  'text.upper': 'Ctrl+Shift+U', 'text.lower': 'Ctrl+U', 'text.joinLines': 'Ctrl+Shift+J', 'text.sortDialog': 'Ctrl+K Ctrl+Shift+S',
  'bookmark.toggle': 'Ctrl+F2', 'bookmark.next': 'F2', 'bookmark.prev': 'Shift+F2', 'bookmark.clear': 'Ctrl+Shift+F2',
  'macro.toggleRecording': 'Ctrl+Shift+R', 'macro.play': 'Ctrl+Shift+M', 'macro.playToEnd': 'Ctrl+K Ctrl+Shift+M',
  'compare.withSaved': 'Ctrl+K D', 'compare.two': 'Ctrl+K C', 'tools.run': 'Ctrl+K R',
  'tools.run1': 'Ctrl+1', 'tools.run2': 'Ctrl+2', 'tools.run3': 'Ctrl+3', 'tools.run4': 'Ctrl+4',
  'editor.action.addSelectionToNextFindMatch': 'Ctrl+D', 'editor.action.selectHighlights': 'Ctrl+Shift+L', 'editor.action.deleteLines': 'Ctrl+Shift+K',
  'editor.action.commentLine': 'Ctrl+/', 'editor.action.blockComment': 'Shift+Alt+A', 'editor.action.moveLinesUpAction': 'Alt+Up', 'editor.action.moveLinesDownAction': 'Alt+Down',
  'editor.action.moveLinesUpAction#2': 'Ctrl+Shift+Up', 'editor.action.moveLinesDownAction#2': 'Ctrl+Shift+Down',
  'editor.action.insertCursorAbove': 'Ctrl+Alt+Up', 'editor.action.insertCursorBelow': 'Ctrl+Alt+Down', 'editor.action.insertCursorAbove#2': 'Shift+Alt+Up', 'editor.action.insertCursorBelow#2': 'Shift+Alt+Down',
  'editor.action.insertLineAfter': 'Ctrl+Enter', 'editor.action.insertLineBefore': 'Ctrl+Shift+Enter', 'editor.action.jumpToBracket': 'Ctrl+Shift+\\', 'editor.action.indentLines': 'Ctrl+]', 'editor.action.outdentLines': 'Ctrl+[',
  'editor.action.formatDocument': 'Shift+Alt+F', 'editor.action.revealDefinition': 'F12', 'editor.action.peekDefinition': 'Alt+F12', 'editor.action.triggerSuggest': 'Ctrl+Space',
  'actions.find': 'Ctrl+F', 'editor.action.startFindReplaceAction': 'Ctrl+H', 'editor.action.nextMatchFindAction': 'F3', 'editor.action.previousMatchFindAction': 'Shift+F3',
  'editor.fold': 'Ctrl+Shift+[', 'editor.unfold': 'Ctrl+Shift+]', 'editor.foldAll': 'Ctrl+K Ctrl+0', 'editor.unfoldAll': 'Ctrl+K Ctrl+J', 'editor.action.expandLineSelection': 'Ctrl+L',
  'edit.selectAll': 'Ctrl+A',
  // ---- debug: F11 steps into while debugging and toggles full screen otherwise (debug.stepInto falls back)
  'debug.continue': 'F5', 'debug.stop': 'Shift+F5', 'debug.restart': 'Ctrl+Shift+F5', 'debug.stepOver': 'F10', 'debug.stepInto': 'F11', 'debug.stepOut': 'Shift+F11', 'debug.toggleBreakpoint': 'F9',
  // ---- lsp: F2 renames when a language server can, otherwise goes to the next bookmark (lsp.rename falls back)
  'lsp.rename': 'F2', 'lsp.references': 'Shift+F12',
};

const MAC = window.textmason?.platform === 'darwin';
export function normalizeEvent(e) {
  const parts = [];
  if (MAC ? e.metaKey : e.ctrlKey) parts.push('Ctrl');
  if (MAC && e.ctrlKey) parts.push('MacCtrl');
  if (!MAC && e.metaKey) parts.push('Meta');
  if (e.shiftKey) parts.push('Shift'); if (e.altKey) parts.push('Alt');
  let k = e.key;
  const codeMap = { Backquote: '`', Backslash: '\\', BracketLeft: '[', BracketRight: ']', Comma: ',', Period: '.', Slash: '/', Semicolon: ';', Quote: "'", Minus: '-', Equal: '=' };
  if (codeMap[e.code]) k = codeMap[e.code];
  else if (/^Key[A-Z]$/.test(e.code)) k = e.code.slice(3);
  else if (/^Digit\d$/.test(e.code)) k = e.code.slice(5);
  else if (/^Numpad\d$/.test(e.code)) k = 'Num' + e.code.slice(6);
  else if (k === ' ') k = 'Space'; else if (k.startsWith('Arrow')) k = k.slice(5); else if (k.length === 1) k = k.toUpperCase();
  if (['Control', 'Shift', 'Alt', 'Meta'].includes(k)) return null;
  parts.push(k); return parts.join('+');
}
const canon = (k) => k.split(' ').map((c) => { const p = c.split('+'); const key = p.pop(); const mods = ['Ctrl', 'MacCtrl', 'Meta', 'Shift', 'Alt'].filter((m) => p.some((x) => x.toLowerCase() === m.toLowerCase() || (m === 'Ctrl' && /^(cmd|cmdorctrl|control)$/i.test(x)))); return [...mods, key.length === 1 ? key.toUpperCase() : key[0].toUpperCase() + key.slice(1)].join('+'); }).join(' ');

export const keybindings = {
  map: new Map(), // canon key -> command id
  byCommand: new Map(), // command -> [keys]
  pending: null, pendingTimer: null,
  load(userOverrides = []) {
    this.map.clear(); this.byCommand.clear();
    const add = (cmd, key) => { const id = cmd.replace(/#\d+$/, ''); const k = canon(key); this.map.set(k, id); if (!this.byCommand.has(id)) this.byCommand.set(id, []); this.byCommand.get(id).push(k); };
    for (const [cmd, key] of Object.entries(DEFAULT_KEYMAP)) add(cmd, key);
    for (const o of userOverrides) { // [{key, command}] ; command "-id" removes
      if (!o || !o.key) continue; const k = canon(o.key);
      if (o.command?.startsWith('-')) { if (this.map.get(k) === o.command.slice(1)) this.map.delete(k); const arr = this.byCommand.get(o.command.slice(1)); if (arr) this.byCommand.set(o.command.slice(1), arr.filter((x) => x !== k)); continue; }
      const prev = this.map.get(k); if (prev) { const arr = this.byCommand.get(prev); if (arr) this.byCommand.set(prev, arr.filter((x) => x !== k)); }
      add(o.command, o.key);
    }
  },
  keyFor: (id) => keybindings.byCommand.get(id)?.[0] || '',
  conflicts() { const seen = new Map(); const out = []; for (const [cmd, key] of Object.entries(DEFAULT_KEYMAP)) { const k = canon(key); if (seen.has(k) && seen.get(k) !== cmd.replace(/#\d+$/, '')) out.push([k, seen.get(k), cmd]); seen.set(k, cmd.replace(/#\d+$/, '')); } return out; },
  /** Returns command id if the event completes a binding, 'pending' for a chord prefix, or null. */
  resolve(e) {
    const k = normalizeEvent(e); if (!k) return null;
    if (this.scope && !this.scope(e, this.pending ? null : this.map.get(k))) return null; // ---- terminal: a focused terminal keeps its keys
    const full = this.pending ? this.pending + ' ' + k : k;
    clearTimeout(this.pendingTimer);
    if (this.map.has(full)) { this.pending = null; return this.map.get(full); }
    const isPrefix = [...this.map.keys()].some((b) => b.startsWith(full + ' '));
    if (isPrefix) { this.pending = full; this.pendingTimer = setTimeout(() => { this.pending = null; keybindings.onPending?.(null); }, 2500); keybindings.onPending?.(full); return 'pending'; }
    const wasPending = !!this.pending; this.pending = null; if (wasPending) { keybindings.onPending?.(null); return 'swallow'; }
    return null;
  },
  canon, onPending: null,
  scope: null, // ---- terminal: (event, commandId) => false hands the key to the focused element instead

};
export const displayKey = (k) => (MAC ? k.replace(/Ctrl/g, '⌘').replace(/MacCtrl/g, '⌃').replace(/Alt/g, '⌥').replace(/Shift/g, '⇧') : k);
