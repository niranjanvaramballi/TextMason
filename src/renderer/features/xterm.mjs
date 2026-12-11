// Integrated terminal (FR-X04): xterm.js views bound to main-process PTYs over the pty:* channels.
import { Terminal } from '/vendor/xterm/lib/xterm.mjs';
import { FitAddon } from '/vendor/xterm-fit/lib/addon-fit.mjs';
import { findTermLinks, resolveTermPath, osc7Path } from '/core/termlinks.mjs';
import { el, invoke, on } from '../util.mjs';
import { keybindings } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick } from '../ui.mjs';

const MAC = window.textmason.platform === 'darwin';
const WIN = window.textmason.platform === 'win32';
// Workbench commands that still work while a terminal has focus; every other binding goes to the shell.
const PASS_THROUGH = new Set(['terminal.toggle', 'terminal.new', 'terminal.kill', 'view.togglePanel', 'workbench.commandPalette', 'workbench.quickOpen', 'workbench.switchDocument', 'workbench.switchDocumentBack']);

const ANSI = ['black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white'];
const PALETTES = {
  dark: ['#1c1f26', '#f0605a', '#6fc28b', '#e6c25a', '#6aa7e8', '#c792ea', '#5fc4c8', '#d9d6cf', '#6b6862', '#ff7b74', '#8bdca4', '#f5d77a', '#8cc0f5', '#dab0f5', '#82dde0', '#ffffff'],
  light: ['#2a2723', '#b8312b', '#2f7d45', '#8a6a0c', '#1f5fae', '#8a3d9e', '#167a80', '#8f8c86', '#6f6a62', '#d0453e', '#3a9656', '#a27f12', '#2f74cc', '#a352b8', '#1f939a', '#4a4640'],
  hc: ['#000000', '#ff6b6b', '#7cfc00', '#ffd400', '#6cb6ff', '#ff7aff', '#00ffff', '#ffffff', '#c0c0c0', '#ff9090', '#a6ff4d', '#ffe866', '#99ccff', '#ffa6ff', '#80ffff', '#ffffff'],
};
function xtermTheme() {
  const cls = document.body.className; const kind = /theme-\S*-light/.test(cls) ? 'light' : /theme-\S*-hc/.test(cls) ? 'hc' : 'dark';
  const css = getComputedStyle(document.body); const v = (n) => css.getPropertyValue(n).trim();
  const theme = { background: v('--bg'), foreground: v('--fg'), cursor: v('--accent'), cursorAccent: v('--bg'), selectionBackground: v('--sel'), selectionInactiveBackground: v('--sel') };
  PALETTES[kind].forEach((c, i) => { theme[(i < 8 ? '' : 'bright') + (i < 8 ? ANSI[i] : ANSI[i - 8][0].toUpperCase() + ANSI[i - 8].slice(1))] = c; });
  return theme;
}
function xtermOptions() {
  const s = state.settings;
  return { fontFamily: s['editor.fontFamily'], fontSize: s['terminal.fontSize'] > 0 ? s['terminal.fontSize'] : Math.max(8, (s['editor.fontSize'] || 14) - 1), scrollback: Number.isInteger(s['terminal.scrollback']) && s['terminal.scrollback'] >= 0 ? s['terminal.scrollback'] : 5000 };
}

export class XtermPanel {
  /** host: element the terminal views go in; select: the terminal selector; openAt(file, line, column); onEmpty() after the last one is killed. */
  constructor({ host, select, info, openAt, onEmpty }) {
    Object.assign(this, { host, select, info, openAt, onEmpty });
    this.terms = new Map(); this.active = null;
    if (!document.querySelector('link[href="/vendor/xterm/css/xterm.css"]')) document.head.append(el('link', { rel: 'stylesheet', href: '/vendor/xterm/css/xterm.css' }));
    keybindings.scope = (e, id) => !e.target?.closest?.('.xterm') || PASS_THROUGH.has(id) || (MAC && e.metaKey);
    on('pty:data', ({ id, data }) => { const t = this.terms.get(id); if (t) t.term.write(data, () => invoke('pty:ack', id, data.length)); });
    on('pty:exit', ({ id, code, signal }) => this.#exited(id, code, signal));
    let frame = 0;
    new ResizeObserver(() => { cancelAnimationFrame(frame); frame = requestAnimationFrame(() => this.fit()); }).observe(host);
    new MutationObserver(() => { const theme = xtermTheme(); for (const t of this.terms.values()) t.term.options.theme = theme; }).observe(document.body, { attributes: true, attributeFilter: ['class'] });
    emitter.on('settings', () => { const o = xtermOptions(); for (const t of this.terms.values()) Object.assign(t.term.options, o); this.fit(); });
  }
  get size() { return this.terms.size; }
  hasFocus() { return !!document.activeElement?.closest?.('.xterm'); }

  async create({ shellId, cwd } = {}) {
    const view = el('div', { class: 'xterm-view' });
    this.host.append(view);
    const term = new Terminal({ ...xtermOptions(), theme: xtermTheme(), allowProposedApi: false, cursorBlink: true, macOptionIsMeta: false, rightClickSelectsWord: true });
    const fit = new FitAddon(); term.loadAddon(fit); term.open(view);
    try { fit.fit(); } catch { /* hidden host: fitted on the next resize */ }
    let info;
    try { info = await invoke('pty:create', { shellId, cwd, folder: state.folder || undefined, cols: term.cols, rows: term.rows }); } catch (e) { term.dispose(); view.remove(); throw e; }
    const t = { id: info.id, term, fit, view, cwd: info.cwd, shell: info.shell, exited: false, option: el('option', { value: info.id }, `${info.id}: ${info.shell}`) };
    this.terms.set(t.id, t);
    term.onData((d) => { if (!t.exited) invoke('pty:write', t.id, d); });
    term.onResize(({ cols, rows }) => { if (!t.exited) invoke('pty:resize', t.id, cols, rows); });
    term.attachCustomKeyEventHandler((e) => this.#key(t, e));
    term.registerLinkProvider({ provideLinks: (y, cb) => this.#links(t, y).then(cb) });
    term.parser.registerOscHandler(7, (data) => { t.osc7 = osc7Path(data); return true; });
    this.select.append(t.option);
    this.show(t.id);
    return t;
  }
  show(id) {
    const t = this.terms.get(+id); if (!t) return;
    this.active = t.id; this.select.value = String(t.id);
    for (const x of this.terms.values()) x.view.classList.toggle('active', x === t);
    this.fit(); t.term.focus();
  }
  fit() {
    const t = this.terms.get(this.active);
    if (t && this.host.clientWidth > 0 && this.host.clientHeight > 0) { try { t.fit.fit(); } catch { /* not rendered yet */ } }
  }
  focus() { this.terms.get(this.active)?.term.focus(); }
  kill(id = this.active) {
    const t = this.terms.get(id); if (!t) return;
    if (!t.exited) invoke('pty:kill', t.id);
    this.terms.delete(t.id); t.term.dispose(); t.view.remove(); t.option.remove();
    const next = [...this.terms.keys()].pop();
    if (next) this.show(next); else { this.active = null; this.onEmpty(); }
  }
  async pickShell() {
    const pick = await quickPick(this.info.shells.map((s) => ({ label: s.name, description: s.path, id: s.id })), { placeholder: 'Select a shell for the new terminal' });
    if (pick) await this.create({ shellId: pick.id });
  }

  #exited(id, code, signal) {
    const t = this.terms.get(id); if (!t) return;
    t.exited = true; t.option.textContent = `${t.id}: ${t.shell} (exited)`;
    t.term.write(`\r\n\x1b[2m[Process exited with code ${code}${signal ? `, signal ${signal}` : ''}]\x1b[0m\r\n`);
  }
  /** Copy/paste on Ctrl+Shift+C/V (Cmd+C/V on macOS); Ctrl+C copies only with a selection, else it interrupts. */
  #key(t, e) {
    if (e.type !== 'keydown') return true;
    const { term } = t; const plainCtrl = e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey;
    const copy = e.code === 'KeyC' && (MAC ? e.metaKey : (e.ctrlKey && e.shiftKey) || (plainCtrl && term.hasSelection()));
    if (copy) { if (term.hasSelection()) { invoke('clipboard:write', term.getSelection()); term.clearSelection(); } e.preventDefault(); return false; }
    const paste = e.code === 'KeyV' && (MAC ? e.metaKey : (e.ctrlKey && e.shiftKey) || (WIN && plainCtrl));
    if (paste) { e.preventDefault(); invoke('clipboard:read').then((text) => { if (text) term.paste(text); }); return false; }
    return true;
  }
  /** Folders relative links may be relative to: OSC 7 announcement, the shell's folder now (cached briefly), the start folder. */
  async #cwds(t) {
    if (!t.live || Date.now() - t.live.at > 1000) t.live = { at: Date.now(), dir: t.exited ? null : await invoke('pty:cwd', t.id).catch(() => null) };
    return [...new Set([t.osc7, t.live.dir, t.cwd].filter(Boolean))];
  }
  async #resolve(t, name) {
    for (const cwd of await this.#cwds(t)) {
      const file = resolveTermPath(name, { cwd, home: state.info?.home, windows: WIN });
      const st = file && await invoke('fs:stat', file).catch(() => null);
      if (st?.exists && !st.isDir) return file;
    }
    return null;
  }
  async #links(t, y) {
    const line = t.term.buffer.active.getLine(y - 1); if (!line) return undefined;
    const found = findTermLinks(line.translateToString(true)); if (!found.length) return undefined;
    const links = await Promise.all(found.map(async (l) => {
      const file = await this.#resolve(t, l.file);
      if (!file) return null;
      return { range: { start: { x: l.start + 1, y }, end: { x: l.end, y } }, text: l.text, decorations: { underline: true, pointerCursor: true }, activate: () => this.openAt(file, l.line, l.column) };
    }));
    return links.filter(Boolean);
  }
}
