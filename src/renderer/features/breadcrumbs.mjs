// Breadcrumb bar (FR-WS-009): folder path of the active file and the enclosing symbols at the cursor.
import { el, debounce, relPath, joinPath } from '../util.mjs';
import { saveSettings } from './settings.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { outline, symbolChain } from '/core/outline.mjs';
import * as wb from '../workbench.mjs';

const cache = new WeakMap(); // model -> {version, syms (sorted by line), at}
// Re-parse at most every 500 ms while typing; render with the previous symbols in between.
function symbolsOf(m, rerender) {
  const c = cache.get(m); const v = m.getVersionId();
  if (c && (c.version === v || Date.now() - c.at < 500)) { if (c.version !== v) setTimeout(rerender, 520); return c.syms; }
  const syms = m.getValueLength() > 3e6 ? [] : outline(m.getValue(), m.getLanguageId()).sort((a, b) => a.line - b.line);
  cache.set(m, { version: v, syms, at: Date.now() }); return syms;
}
const crumb = (text, cls, title, run) => el('button', { class: 'bc-item ' + cls, title, onclick: run }, text);

function render(g) {
  if (!g.crumbs) {
    g.crumbs = el('div', { class: 'breadcrumbs', role: 'navigation', 'aria-label': 'Breadcrumbs' }); g.el.insertBefore(g.crumbs, g.tabsEl.nextSibling);
    g.editor.onDidChangeCursorPosition(debounce(() => render(g), 120));
  }
  const d = wb.docs.get(g.active); const on = state.settings['breadcrumbs.enabled'] !== false;
  g.crumbs.style.display = on && d?.kind === 'text' ? '' : 'none'; if (!on || d?.kind !== 'text') return;
  g.crumbs.innerHTML = '';
  const inFolder = d.path && state.folder && relPath(state.folder, d.path) !== d.path;
  const parts = d.path ? (inFolder ? relPath(state.folder, d.path) : d.path).split(/[\\/]/).filter(Boolean) : [d.displayName];
  let acc = inFolder ? state.folder : (d.path?.startsWith('/') ? '/' : '');
  parts.forEach((p, i) => {
    acc = acc ? joinPath(acc, p) : p; const last = i === parts.length - 1; const target = acc;
    if (i) g.crumbs.append(el('span', { class: 'bc-sep', 'aria-hidden': 'true' }, '›'));
    g.crumbs.append(crumb(p, last ? 'file' : '', last ? d.path || d.displayName : target, last ? () => registry.run('explorer.reveal') : () => registry.run('explorer.revealPath', { path: target })));
  });
  if (!d.model || d.model.isDisposed() || g.editor.getModel() !== d.model) return;
  const line = g.editor.getPosition()?.lineNumber || 1;
  for (const s of symbolChain(symbolsOf(d.model, () => render(g)), line)) {
    g.crumbs.append(el('span', { class: 'bc-sep', 'aria-hidden': 'true' }, '›'), crumb(s.name, 'sym', `${s.kind} ${s.name} (line ${s.line}) — all symbols`, () => registry.run('nav.gotoSymbol')));
  }
}

export function installBreadcrumbs() {
  const all = () => wb.groups.forEach((g) => render(g));
  emitter.on('active', (doc, g) => (g ? render(g) : all()));
  emitter.on('settings', all);
  emitter.on('doc:saved', all);
  registry.register('view.breadcrumbs', { title: 'Toggle Breadcrumbs', category: 'View', run: () => saveSettings({ 'breadcrumbs.enabled': state.settings['breadcrumbs.enabled'] === false }) });
  setTimeout(all, 0);
}
