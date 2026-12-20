// Bottom panel: Results (search hits), Output (tool output with clickable file:line), Terminal (Basic).
import { el, icon, invoke, on, escapeHtml, stripAnsi, basename, relPath } from '../util.mjs';
import { parseOutputLine } from '/core/tooling.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { toast } from '../ui.mjs';
import * as wb from '../workbench.mjs';

const tabs = new Map(); let activeTab = 'results';
export function showPanel(id) {
  document.body.classList.remove('no-panel'); activeTab = id;
  for (const [k, t] of tabs) { t.btn.classList.toggle('active', k === id); t.view.classList.toggle('active', k === id); }
  tabs.get(id)?.onShow?.();
}
function addTab(id, label, view, onShow) {
  const btn = el('button', { class: 'ptab', role: 'tab', onclick: () => showPanel(id) }, label);
  const bar = document.getElementById('panel-tabs'); bar.insertBefore(btn, bar.querySelector('.spacer'));
  document.getElementById('panel-body').append(view); tabs.set(id, { btn, view, onShow });
}

export const results = { el: null, clear() { this.el.innerHTML = ''; }, header(text) { this.el.append(el('div', { class: 'output-line meta' }, text)); } };
export function addResultFile(file, matches, { root = state.folder, onClick } = {}) {
  const head = el('div', { class: 'row-item', style: { paddingLeft: '8px' }, title: file }, el('span', { class: 'twisty' }, '▾'), el('span', { class: 'label' }, basename(file)), el('span', { class: 'desc' }, relPath(root, file)), el('span', { class: 'badge' }, String(matches.length)));
  const body = el('div');
  head.addEventListener('click', () => { const hidden = body.style.display === 'none'; body.style.display = hidden ? '' : 'none'; head.firstChild.textContent = hidden ? '▾' : '▸'; });
  for (const m of matches) {
    const pre = m.text.slice(0, m.offsetInText ?? m.column - 1); const hit = m.text.slice(m.offsetInText ?? m.column - 1, (m.offsetInText ?? m.column - 1) + m.length); const post = m.text.slice((m.offsetInText ?? m.column - 1) + m.length);
    const row = el('div', { class: 'row-item mono', style: { paddingLeft: '36px', fontSize: '12px' }, html: `<span class="desc" style="min-width:42px;text-align:right">${m.line}</span><span class="label">${escapeHtml(pre.trimStart().slice(-80))}<span class="hit">${escapeHtml(hit)}</span>${escapeHtml(post.slice(0, 200))}</span>` });
    row.addEventListener('click', () => (onClick ? onClick(m) : openAt(file, m.line, m.column, m.length)));
    body.append(row);
  }
  results.el.append(head, body);
}
export async function openAt(file, line, column = 1, length = 0) {
  (await import('../app.mjs')).pushNav();
  const sel = new monaco.Range(line, column, line, column + length);
  await wb.openAndShow(file, { selection: sel });
}
/* global monaco */

// ---- Output
export const output = {
  el: null, cwd: null, pattern: null,
  clear(title, cwd) { this.el.innerHTML = ''; this.cwd = cwd || null; this.pattern = state.settings['tools.outputPattern'] || null; if (title) this.el.append(el('div', { class: 'output-line meta' }, title)); },
  append(text, kind = '') {
    const at = this.el.scrollTop + this.el.clientHeight >= this.el.scrollHeight - 4;
    for (const line of stripAnsi(text).replace(/\r\n/g, '\n').split('\n')) {
      if (line === '' && kind !== 'meta') continue;
      const loc = parseOutputLine(line, this.pattern);
      const n = el('div', { class: 'output-line mono ' + kind + (loc ? ' link' : '') }, line);
      if (loc) n.addEventListener('click', () => this.open(loc));
      this.el.append(n);
    }
    if (at) this.el.scrollTop = this.el.scrollHeight;
  },
  async open(loc) {
    let f = loc.file; const isAbs = /^([A-Za-z]:[\\/]|\/|\\\\)/.test(f);
    if (!isAbs && this.cwd) f = this.cwd + (window.textmason.platform === 'win32' ? '\\' : '/') + f;
    const st = await invoke('fs:stat', f); if (!st.exists) return toast('File not found: ' + f, 'err');
    openAt(f, loc.line, loc.column);
  },
};

// ---- Terminal: xterm.js on a real PTY (features/xterm.mjs). The Basic line-mode terminal below is the fallback
// when node-pty cannot load in the main process.
let pty = null; let mode = null; let creating = null;
const terms = new Map(); let activeTerm = null;
function termView() { return tabs.get('terminal').view; }
function terminalMode() {
  return mode ||= (async () => {
    const tv = termView(); const notice = tv.querySelector('.term-notice');
    try {
      const info = await invoke('pty:info');
      if (!info.available) throw new Error(info.error);
      const { XtermPanel } = await import('./xterm.mjs');
      pty = new XtermPanel({ host: tv.querySelector('.term-host'), select: document.getElementById('term-select'), info, openAt, onEmpty: () => document.body.classList.add('no-panel') });
      tv.querySelector('.term-shell-pick').hidden = false;
      return 'pty';
    } catch (e) {
      notice.textContent = `Full terminal unavailable (${e.message}); using the Basic line-mode terminal.`;
      return 'basic';
    }
  })();
}
async function newTerminal(opts = {}) {
  const run = async () => {
    const m = await terminalMode(); showPanel('terminal');
    if (m === 'pty') { try { await pty.create(opts); } catch (e) { toast('Could not start terminal: ' + e.message, 'err'); } } else await newBasicTerminal(opts);
  };
  creating = run(); try { await creating; } finally { creating = null; }
}
/** A remote shell (SSH, container) in the terminal panel; open(cols, rows) starts it and resolves to {id, title}. */
export async function newRemoteTerminal(open) {
  const m = await terminalMode(); showPanel('terminal');
  if (m !== 'pty') throw new Error('Remote terminals need the full terminal, which is unavailable here.');
  return pty.attachRemote(open);
}
function ensureTerminal() {
  if (creating) return;
  if (pty ? pty.size : terms.size) return pty ? pty.focus() : terms.get(activeTerm)?.input.focus();
  newTerminal();
}
const terminalFocused = () => !!document.activeElement?.closest?.('[data-panel="terminal"]');
function killTerminal() { if (pty) pty.kill(); else if (activeTerm) invoke('term:kill', activeTerm); }

async function newBasicTerminal({ cwd } = {}) {
  const { id, shell } = await invoke('term:create', { cwd: cwd || state.folder || undefined });
  const out = el('div', { class: 'term-out', tabindex: '0' });
  const input = el('input', { class: 'input', placeholder: 'Type a command and press Enter', spellcheck: 'false', 'aria-label': 'Terminal input' });
  const history = []; let hi = 0;
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') { const v = input.value; history.push(v); hi = history.length; invoke('term:write', id, v + (window.textmason.platform === 'win32' ? '\r\n' : '\n')); input.value = ''; }
    else if (e.key === 'ArrowUp') { if (hi > 0) input.value = history[--hi]; e.preventDefault(); } else if (e.key === 'ArrowDown') { input.value = hi < history.length - 1 ? history[++hi] : (hi = history.length, ''); e.preventDefault(); }
    else if (e.key === 'c' && e.ctrlKey && !input.selectionStart && !input.value) { invoke('term:kill', id); }
    e.stopPropagation();
  });
  const sel = document.getElementById('term-select');
  const view = el('div', { class: 'term', 'data-term': id }, out, el('div', { class: 'term-in' }, el('span', { class: 'term-badge', title: 'Basic terminal: line-based, no full-screen programs. Use “Open in External Terminal” for interactive tools.' }, 'Basic'), input));
  termView().querySelector('.term-host').append(view);
  terms.set(id, { out, input, view, shell, cwd });
  sel.append(el('option', { value: id }, `${id}: ${basename(shell)}`)); sel.value = id; switchTerm(id);
  input.focus();
}
function switchTerm(id) { activeTerm = +id; for (const [k, t] of terms) t.view.style.display = k === activeTerm ? '' : 'none'; }

export function installPanel() {
  const bar = document.getElementById('panel-tabs'); bar.append(el('div', { class: 'spacer' }));
  results.el = el('div', { class: 'pview', role: 'tabpanel' }); addTab('results', 'Results', results.el);
  output.el = el('div', { class: 'pview', role: 'tabpanel' }); addTab('output', 'Output', output.el);
  const tv = el('div', { class: 'pview flex', role: 'tabpanel', 'data-panel': 'terminal' },
    el('div', { class: 'ctoolbar' }, el('select', { class: 'input', id: 'term-select', 'aria-label': 'Terminals', onchange: (e) => (pty ? pty.show(e.target.value) : switchTerm(e.target.value)) }), el('button', { class: 'icon-btn', title: 'New Terminal', html: icon('plus', 'sm'), onclick: () => newTerminal() }), el('button', { class: 'icon-btn term-shell-pick', hidden: true, title: 'New Terminal with Shell…', html: icon('down', 'sm'), onclick: () => registry.run('terminal.newWithShell') }), el('button', { class: 'icon-btn', title: 'Kill Terminal', html: icon('trash', 'sm'), onclick: killTerminal }), el('button', { class: 'icon-btn', title: 'Open in External Terminal', html: icon('external', 'sm'), onclick: () => invoke('term:external', state.folder) }), el('span', { class: 'muted small term-notice' })),
    el('div', { class: 'term-host', style: { flex: 1, position: 'relative', overflow: 'hidden', display: 'flex', flexDirection: 'column' } }));
  addTab('terminal', 'Terminal', tv, ensureTerminal);
  bar.append(el('button', { class: 'icon-btn', title: 'Close Panel', html: icon('close', 'sm'), onclick: () => registry.run('view.togglePanel') }));
  on('term:data', ({ id, data }) => { const t = terms.get(id); if (!t) return; const at = t.out.scrollTop + t.out.clientHeight >= t.out.scrollHeight - 4; t.out.append(stripAnsi(data).replace(/\r(?!\n)/g, '').replace(/^\S*sh: (cannot set terminal process group.*|no job control in this shell)\r?\n/gm, '')); if (at) t.out.scrollTop = t.out.scrollHeight; });
  on('term:exit', ({ id, code }) => { const t = terms.get(id); if (t) { t.out.append(`\n[process exited with code ${code}]\n`); t.input.disabled = true; } });
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Terminal' });
  R('terminal.new', 'New Terminal', (args) => newTerminal(args || {}));
  R('terminal.newWithShell', 'New Terminal with Shell…', async () => { if ((await terminalMode()) === 'pty') { showPanel('terminal'); await pty.pickShell(); } else newTerminal(); });
  R('terminal.kill', 'Kill Terminal', killTerminal);
  R('terminal.toggle', 'Toggle Terminal', () => {
    if (document.body.classList.contains('no-panel') || activeTab !== 'terminal') showPanel('terminal');
    // focus after the key event is done: the terminal still handles the same keydown and would take focus back as it hides
    else if (terminalFocused()) { document.body.classList.add('no-panel'); wb.activeEditor()?.focus(); setTimeout(() => { if (!document.activeElement?.closest('.monaco-editor')) wb.activeEditor()?.focus(); }); } else ensureTerminal();
  });
  R('terminal.external', 'Open in External Terminal', () => invoke('term:external', state.folder || (wb.activeDoc()?.path ? wb.activeDoc().path.replace(/[\\/][^\\/]*$/, '') : undefined)));
  registry.register('view.results', { title: 'Show Results Panel', category: 'View', run: () => showPanel('results') });
  registry.register('view.output', { title: 'Show Output Panel', category: 'View', run: () => showPanel('output') });
  showPanel('results'); if (!state.settings['workbench.panel.visible']) document.body.classList.add('no-panel');
}
