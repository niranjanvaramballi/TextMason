// Extensions: sidebar view, install confirmation, declarative contributions (languages, grammars, snippets,
// themes, commands, menus, keybindings) and the renderer side of the extension host bridge (UI requests,
// status bar items, output channels, Monaco providers, document mirror). Extension code never runs here.
import { el, invoke, on, debounce, basename } from '../util.mjs';
import { quickPick, inputBox, toast } from '../ui.mjs';
import { state, emitter } from '../state.mjs';
import { registry, keybindings } from '../commands.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { applyTheme, saveSettings } from './settings.mjs';
import { detectLanguage } from './languages.mjs';
import { compileMonarch, compileLanguageConfiguration, foldingRanges, validateUdl } from '/core/udl.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const ICON = '<svg class="i" viewBox="0 0 24 24" aria-hidden="true"><rect x="4" y="4" width="7" height="7" rx="1"/><rect x="13" y="4" width="7" height="7" rx="1"/><rect x="4" y="13" width="7" height="7" rx="1"/><path d="M16.5 13v7M13 16.5h7"/></svg>';
const MAX_MIRROR = 5 * 1024 * 1024;
const STATE_LABEL = { active: 'active', activating: 'activating…', inactive: 'not active', failed: 'failed', crashed: 'crashed', invalid: 'invalid' };

let list = []; let contrib = null; let selected = null;
let tab = 'installed'; // sidebar tab: 'installed' | 'marketplace'
let market = null; let marketError = null; let marketQuery = ''; let marketBusy = false; const marketInstalling = new Set();
let declarative = []; // Monaco disposables for declarative contributions
const ours = new Set(); // command ids registered from manifests
const dynamic = new Set(); // command ids registered by running extensions without a manifest entry
const addedKeys = []; // [canonKey, commandId]
const providers = new Map(); // handle -> IDisposable
const statusItems = new Map(); // key -> element
const channels = new Map([['Extensions', []]]); let activeChannel = 'Extensions'; let outputView = null;
const mirrored = new Set(); // doc ids sent to the host
const firedLanguages = new Set();

const extOf = (id) => list.find((x) => x.id === id);
const report = (e) => { log(`[error] ${e?.message || e}`); toast(e?.message || String(e), 'err', { timeout: 6000 }); };

// ------------------------------------------------------------------ output channels (panel tab "Extension Output")
function log(text, channel = 'Extensions') {
  if (!channels.has(channel)) channels.set(channel, []);
  const lines = channels.get(channel); lines.push(...String(text).replace(/\r\n/g, '\n').replace(/\n$/, '').split('\n'));
  if (lines.length > 5000) lines.splice(0, lines.length - 5000);
  if (outputView && activeChannel === channel) renderOutput(); else if (outputView) renderChannelPicker();
}
function renderChannelPicker() {
  const sel = outputView.querySelector('select'); sel.innerHTML = '';
  for (const name of channels.keys()) sel.append(el('option', { value: name, selected: name === activeChannel }, name));
}
function renderOutput() {
  renderChannelPicker();
  const body = outputView.querySelector('.ext-output'); const at = body.scrollTop + body.clientHeight >= body.scrollHeight - 4;
  body.textContent = (channels.get(activeChannel) || []).join('\n');
  if (at) body.scrollTop = body.scrollHeight;
}
function installOutputTab() {
  const bar = document.getElementById('panel-tabs'); const panelBody = document.getElementById('panel-body');
  outputView = el('div', { class: 'pview flex', role: 'tabpanel', 'data-panel': 'extensions-output' },
    el('div', { class: 'ctoolbar' }, el('select', { class: 'input', 'aria-label': 'Output channel', onchange: (e) => { activeChannel = e.target.value; renderOutput(); } }),
      el('button', { class: 'btn small', onclick: () => { channels.set(activeChannel, []); renderOutput(); } }, 'Clear')),
    el('pre', { class: 'ext-output mono' }));
  const btn = el('button', { class: 'ptab', role: 'tab', onclick: () => showOutput() }, 'Extension Output');
  bar.insertBefore(btn, bar.querySelector('.spacer')); panelBody.append(outputView);
  // the other panel tabs do not know about this one: step aside when one of them is chosen
  bar.addEventListener('click', (e) => { const t = e.target.closest('.ptab'); if (t && t !== btn) { btn.classList.remove('active'); outputView.classList.remove('active'); } }, true);
  outputView.tab = btn; renderOutput();
}
function showOutput(channel) {
  if (channel) activeChannel = channel;
  document.body.classList.remove('no-panel');
  for (const n of document.querySelectorAll('#panel-tabs .ptab, #panel-body .pview')) n.classList.remove('active');
  outputView.tab.classList.add('active'); outputView.classList.add('active'); renderOutput();
}

// ------------------------------------------------------------------ install / manage
function confirmInstall(info) {
  return new Promise((resolve) => {
    const done = (v) => { overlay.remove(); resolve(v); };
    const perms = info.permissions.length
      ? el('ul', { class: 'ext-perms' }, info.permissions.map((p) => el('li', {}, el('b', {}, p.id), ' — ', p.description)))
      : el('p', { class: 'muted small' }, 'No special permissions requested.');
    const dlg = el('div', { class: 'dialog ext-confirm', role: 'dialog', 'aria-label': 'Install extension', tabindex: '-1' },
      el('h2', {}, `Install ${info.displayName} ${info.version}?`),
      el('div', { class: 'pad' },
        el('div', { class: 'muted small' }, `${info.id} · publisher ${info.publisher}${info.replaces ? ` · replaces version ${info.replaces}` : ''}`),
        info.description ? el('p', {}, info.description) : null,
        el('div', { class: 'section-h' }, el('span', { class: 't' }, 'Permissions')), perms,
        el('p', { class: 'small' }, info.hasCode
          ? 'This extension runs code in the TextMason extension host. Extension code is a Node.js program on your computer: TextMason limits which of its APIs it may use, but cannot fully sandbox it. Install only extensions you trust.'
          : 'This extension is declarative (languages, snippets, themes, commands): it runs no code.'),
        info.warnings.length ? el('p', { class: 'small warn' }, info.warnings.join(' · ')) : null),
      el('div', { class: 'actions' }, el('button', { class: 'btn', onclick: () => done(false) }, 'Cancel'), el('button', { class: 'btn primary', onclick: () => done(true) }, 'Install')));
    const overlay = el('div', { class: 'overlay', onmousedown: (e) => { if (e.target === overlay) done(false); } }, dlg);
    dlg.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Escape') done(false); if (e.key === 'Enter') done(true); });
    document.getElementById('overlay-host').append(overlay); dlg.focus();
  });
}
async function installFrom(kind, arg) {
  let p = typeof arg === 'string' ? arg : arg?.path;
  if (!p) { [p] = await invoke('dialog:open', kind === 'folder' ? { folder: true } : {}); if (!p) return null; }
  if (kind === 'zip' && !/\.zip$/i.test(p)) return report(new Error(`${basename(p)} is not a .zip file`));
  let info;
  try { info = await invoke('ext:inspect', p); } catch (e) { return report(cleanError(e)); }
  return confirmAndInstall(info);
}
/** Shows the confirmation for staged package info (from ext:inspect or ext:marketplaceInstall) and installs it. */
async function confirmAndInstall(info) {
  if (!(await confirmInstall(info))) { invoke('ext:discard', info.token); return null; }
  try { await invoke('ext:install', info.token); toast(`Installed ${info.displayName} ${info.version}`, 'ok'); selected = info.id; return info.id; }
  catch (e) { const err = cleanError(e); if (err.message === 'installation cancelled') { toast('Installation cancelled', 'info'); return null; } return report(err); }
}
const cleanError = (e) => new Error(String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, ''));
async function pickExtension(placeholder, filter = () => true) {
  const p = await quickPick(list.filter(filter).map((x) => ({ label: x.displayName, description: `${x.id} ${x.version}`, id: x.id })), { placeholder, matchOnDescription: true });
  return p?.id;
}
async function manage(op, arg, filter, placeholder) {
  const id = (typeof arg === 'string' ? arg : arg?.id) || (await pickExtension(placeholder, filter)); if (!id) return;
  try { await op(id); } catch (e) { report(cleanError(e)); }
}

// ------------------------------------------------------------------ declarative contributions
const KIND = () => monaco.languages.CompletionItemKind;
const toRegex = (v) => (typeof v === 'string' ? new RegExp(v) : v);
function toLanguageConfiguration(c) {
  const pair = (p) => (Array.isArray(p) ? { open: p[0], close: p[1] } : p);
  const out = { ...c };
  if (c.autoClosingPairs) out.autoClosingPairs = c.autoClosingPairs.map(pair);
  if (c.surroundingPairs) out.surroundingPairs = c.surroundingPairs.map(pair);
  if (c.wordPattern) out.wordPattern = toRegex(c.wordPattern);
  if (c.indentationRules) out.indentationRules = Object.fromEntries(Object.entries(c.indentationRules).map(([k, v]) => [k, toRegex(v)]));
  return out;
}
function snippetList(data) {
  const raw = Array.isArray(data) ? data : Object.entries(data || {}).map(([name, s]) => ({ name, ...s }));
  return raw.filter((s) => s && s.prefix && s.body != null).map((s) => ({ prefix: String(s.prefix), body: Array.isArray(s.body) ? s.body.join('\n') : String(s.body), description: s.description || s.name || 'Snippet' }));
}
function clearDeclarative() {
  declarative.forEach((d) => d.dispose()); declarative = [];
  for (const id of ours) registry.unregister(id); ours.clear();
  for (const [k, id] of addedKeys.splice(0)) {
    if (keybindings.map.get(k) === id) keybindings.map.delete(k);
    const arr = keybindings.byCommand.get(id); if (arr) keybindings.byCommand.set(id, arr.filter((x) => x !== k));
  }
}
function applyKeys() { // also runs after keybindings.load(), which has already dropped our keys
  addedKeys.length = 0; const mac = window.textmason.platform === 'darwin';
  for (const kb of contrib?.keybindings || []) {
    const k = keybindings.canon((mac && kb.mac) || kb.key);
    if (keybindings.map.has(k)) { if (keybindings.map.get(k) !== kb.command) log(`[error] ${kb.extension}: key ${kb.key} is already bound to ${keybindings.map.get(k)}`); continue; }
    keybindings.map.set(k, kb.command); keybindings.byCommand.set(kb.command, [...(keybindings.byCommand.get(kb.command) || []), k]); addedKeys.push([k, kb.command]);
  }
}
function applyContributions(c) {
  clearDeclarative(); contrib = c;
  for (const msg of c.conflicts) log(`[error] ${msg}`);
  const known = new Set(monaco.languages.getLanguages().map((l) => l.id));
  for (const l of c.languages) {
    if (!known.has(l.id)) monaco.languages.register({ id: l.id, extensions: l.extensions, aliases: l.aliases.length ? l.aliases : [l.id], filenames: l.filenames });
    if (l.configuration) declarative.push(monaco.languages.setLanguageConfiguration(l.id, toLanguageConfiguration(l.configuration)));
  }
  for (const g of c.grammars) {
    try {
      // Monarch starts in the first tokenizer state unless told; the Rust back end returns JSON objects with sorted keys, so name 'root'.
      if (g.format === 'monarch') { const data = g.data && !g.data.start && g.data.tokenizer?.root ? { ...g.data, start: 'root' } : g.data; declarative.push(monaco.languages.setMonarchTokensProvider(g.language, data)); continue; }
      const errs = validateUdl(g.data); if (errs.length) throw new Error(errs.join('; '));
      declarative.push(monaco.languages.setMonarchTokensProvider(g.language, compileMonarch(g.data)));
      if (!c.languages.find((l) => l.id === g.language)?.configuration) declarative.push(monaco.languages.setLanguageConfiguration(g.language, compileLanguageConfiguration(g.data)));
      if ((g.data.folding || []).length) declarative.push(monaco.languages.registerFoldingRangeProvider(g.language, { provideFoldingRanges: (model) => foldingRanges(model.getValue(), g.data).map((r) => ({ start: r.start, end: Math.max(r.start, r.end - 1) })) }));
    } catch (e) { log(`[error] [${g.extension}] grammar for ${g.language}: ${e.message}`); }
  }
  for (const s of c.snippets) {
    const items = snippetList(s.data); if (!items.length) continue;
    declarative.push(monaco.languages.registerCompletionItemProvider(s.language, { provideCompletionItems: (model, pos) => {
      const w = model.getWordUntilPosition(pos); const range = new monaco.Range(pos.lineNumber, w.startColumn, pos.lineNumber, w.endColumn);
      return { suggestions: items.map((x) => ({ label: x.prefix, kind: KIND().Snippet, detail: x.description, documentation: x.body, insertText: x.body, insertTextRules: monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet, range })) };
    } }));
  }
  for (const t of c.themes) {
    try { monaco.editor.defineTheme(t.id, { base: ['vs', 'vs-dark', 'hc-black', 'hc-light'].includes(t.data.base) ? t.data.base : 'vs-dark', inherit: t.data.inherit !== false, rules: t.data.rules || [], colors: t.data.colors || {} }); }
    catch (e) { log(`[error] [${t.extension}] theme ${t.id}: ${e.message}`); }
  }
  if (c.themes.some((t) => t.id === state.settings['workbench.theme'])) applyTheme();
  const hidden = new Set(c.menus.commandPalette.filter((m) => m.hidden).map((m) => m.command));
  for (const cmd of c.commands) {
    if (registry.has(cmd.id) && !dynamic.has(cmd.id)) { log(`[error] [${cmd.extension}] command ${cmd.id} clashes with a TextMason command and was skipped`); continue; }
    dynamic.delete(cmd.id); ours.add(cmd.id);
    registry.register(cmd.id, { title: hidden.has(cmd.id) ? undefined : cmd.title, label: cmd.title, category: cmd.category || 'Extension', extension: cmd.extension, run: (args) => runExtCommand(cmd.id, args) });
  }
  for (const m of c.menus['editor/context']) {
    if (!ours.has(m.command)) continue;
    declarative.push(monaco.editor.addEditorAction({ id: 'ext:' + m.command, label: registry.get(m.command).label, contextMenuGroupId: m.group, run: () => registry.run(m.command, undefined, { source: 'ui' }) }));
  }
  applyKeys();
  for (const d of wb.allTextDocs()) { // re-detect documents that a new language claims
    if (!d.path) continue; const lang = detectLanguage(d.path, d.model.getValue().slice(0, 300));
    if (lang !== d.language && c.languages.some((l) => l.id === lang)) monaco.editor.setModelLanguage(d.model, lang);
  }
  emitter.emit('status');
}
async function runExtCommand(id, args) {
  try { return await invoke('ext:executeCommand', id, args === undefined ? [] : [args]); } catch (e) { report(cleanError(e)); return undefined; }
}
async function refresh() {
  list = await invoke('ext:list');
  applyContributions(await invoke('ext:contributions'));
  if (contrib.hasCode) mirrorAll();
  refreshView('extensions');
}

// ------------------------------------------------------------------ host bridge
function resetHostUi() {
  for (const id of dynamic) registry.unregister(id); dynamic.clear();
  for (const d of providers.values()) d.dispose(); providers.clear();
  for (const n of statusItems.values()) n.remove(); statusItems.clear();
}
const position = (p) => ({ lineNumber: p.lineNumber, column: p.column });
const docPayload = (model) => { const d = wb.allTextDocs().find((x) => x.model === model); return { uri: model.uri.toString(), path: d?.path || null, languageId: model.getLanguageId(), version: model.getVersionId(), text: model.getValueLength() > MAX_MIRROR ? '' : model.getValue() }; };
function registerProvider({ handle, kind, languages, triggerCharacters = [] }) {
  const ask = (model, extra) => invoke('ext:provide', handle, { kind, uri: model.uri.toString(), document: docPayload(model), ...extra }).catch(() => null);
  const ds = languages.map((lang) => {
    if (kind === 'completion') return monaco.languages.registerCompletionItemProvider(lang, { triggerCharacters, provideCompletionItems: async (model, pos) => {
      const items = (await ask(model, { position: position(pos) })) || []; const w = model.getWordUntilPosition(pos);
      const range = new monaco.Range(pos.lineNumber, w.startColumn, pos.lineNumber, w.endColumn); const K = KIND();
      return { suggestions: items.map((i) => ({ label: i.label, kind: K[String(i.kind || 'text').replace(/^\w/, (c) => c.toUpperCase())] ?? K.Text, detail: i.detail, documentation: i.documentation, sortText: i.sortText, insertText: i.insertText ?? i.label, insertTextRules: i.snippet ? monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet : undefined, range })) };
    } });
    if (kind === 'hover') return monaco.languages.registerHoverProvider(lang, { provideHover: async (model, pos) => { const h = await ask(model, { position: position(pos) }); return h && { contents: h.contents.map((value) => ({ value })), range: h.range }; } });
    return monaco.languages.registerDocumentFormattingEditProvider(lang, { provideDocumentFormattingEdits: async (model, options) => ((await ask(model, { options: { tabSize: options.tabSize, insertSpaces: options.insertSpaces } })) || []).map((e) => ({ range: e.range, text: e.text })) });
  });
  providers.set(handle, { dispose: () => ds.forEach((d) => d.dispose()) });
}
function statusUpdate(p) {
  let n = statusItems.get(p.key);
  if (!n) {
    n = el('div', { class: 'sb ext-sb', role: 'button', tabindex: '0', 'data-ext-status': p.key, onclick: () => n.dataset.command && registry.run(n.dataset.command, undefined, { source: 'ui' }) });
    statusItems.set(p.key, n);
    const bar = document.getElementById('statusbar'); const spacer = bar.querySelector('.spacer');
    if (p.alignment === 'left') bar.insertBefore(n, spacer); else spacer.after(n);
  }
  n.textContent = p.text || ''; n.title = p.tooltip || ''; n.classList.toggle('click', !!p.command);
  if (p.command) n.dataset.command = p.command; else delete n.dataset.command;
  n.style.display = p.visible && p.text ? '' : 'none';
}
const NOTIFY = {
  'command.register': ({ command }, ext) => { if (registry.has(command)) return; dynamic.add(command); registry.register(command, { extension: ext, run: (args) => runExtCommand(command, args) }); },
  'command.unregister': ({ command }) => { if (dynamic.delete(command)) registry.unregister(command); },
  'provider.register': registerProvider,
  'provider.unregister': ({ handle }) => { providers.get(handle)?.dispose(); providers.delete(handle); },
  'status.update': statusUpdate,
  'status.dispose': ({ key }) => { statusItems.get(key)?.remove(); statusItems.delete(key); },
  'output.append': ({ channel, text }) => log(text, channel),
  'output.clear': ({ channel }) => { channels.set(channel, []); if (outputView) renderOutput(); },
  'output.show': ({ channel }) => showOutput(channel),
};
function showMessage({ severity, message, items }, ext) {
  const kind = severity === 'error' ? 'err' : severity === 'warn' ? 'warn' : 'info';
  const name = extOf(ext)?.displayName || ext;
  if (!items.length) { toast(`${name}: ${message}`, kind, { timeout: 6000 }); return null; }
  return new Promise((resolve) => {
    const t = toast(`${name}: ${message}`, kind, { timeout: 0, actions: [...items.map((label) => ({ label, run: () => resolve(label) })), { label: 'Dismiss', run: () => resolve(null) }] });
    setTimeout(() => { if (t.isConnected) { t.remove(); resolve(null); } }, 30000);
  });
}
function modelFor(uri) { return monaco.editor.getModels().find((m) => m.uri.toString() === uri) || null; }
const REQUESTS = {
  'clipboard.read': () => invoke('clipboard:read'),
  'clipboard.write': ({ text }) => invoke('clipboard:write', text),
  'message.show': showMessage,
  quickPick: async ({ items, placeholder }) => { const p = await quickPick(items.map((x, i) => ({ ...x, i })), { placeholder, matchOnDescription: true }); return p ? p.i : null; },
  inputBox: ({ prompt, value, placeholder }) => inputBox({ prompt, value, placeholder: placeholder || prompt }),
  'command.execute': async ({ command, args }) => { const r = await registry.run(command, args?.[0], { source: 'extension' }); try { return structuredClone(r); } catch { return null; } },
  'editor.edit': ({ uri, edits }) => {
    const model = modelFor(uri); if (!model) throw new Error('the document is no longer open');
    const ed = wb.groups.map((g) => g.editor).find((e) => e.getModel() === model);
    const ops = edits.map((e) => ({ range: e.range, text: e.text, forceMoveMarkers: true }));
    model.pushStackElement(); if (ed) ed.executeEdits('extension', ops); else model.pushEditOperations([], ops, () => null); model.pushStackElement();
    return true;
  },
  'editor.insertSnippet': ({ uri, snippet, range }) => {
    const ed = wb.activeEditor(); if (!ed || ed.getModel()?.uri.toString() !== uri) throw new Error('the document is not in the active editor');
    if (range) ed.setSelection(range); ed.focus(); ed.getContribution('snippetController2').insert(snippet); return true;
  },
};
async function onRequest({ rid, ext, method, params }) {
  try { invoke('ext:respond', rid, { result: (await REQUESTS[method](params, ext)) ?? null }); } catch (e) { invoke('ext:respond', rid, { error: e.message }); }
}
function onEvent(e) {
  if (e.type === 'log') return log(e.text);
  if (e.type === 'request') return onRequest(e);
  if (e.type === 'notify') return NOTIFY[e.method]?.(e.params, e.ext);
  if (e.type === 'hostReset') return resetHostUi();
  if (e.type === 'changed') return refresh();
  if (e.type === 'state') {
    const x = extOf(e.id); if (x) { x.state = e.state; x.error = e.error; }
    if (e.state === 'failed' || e.state === 'crashed') toast(`Extension ${x?.displayName || e.id} ${e.state}: ${e.error}`, 'err', { timeout: 6000, actions: [{ label: 'Show Output', run: () => showOutput('Extensions') }] });
    refreshView('extensions');
  }
}

// ---- document mirror (only while a code extension is installed and enabled)
function mirror(d) {
  if (!contrib?.hasCode || d?.kind !== 'text' || !d.model || d.model.isDisposed()) return false;
  if (!mirrored.has(d.id)) { mirrored.add(d.id); invoke('ext:docEvent', 'docOpen', docPayload(d.model)); }
  return true;
}
function mirrorAll() { for (const d of wb.allTextDocs()) mirror(d); sendActive(); }
const sendActive = debounce(() => {
  const d = wb.activeDoc(); const ed = wb.activeEditor(); if (!contrib?.hasCode) return;
  if (d && !mirror(d)) return;
  invoke('ext:docEvent', 'active', { uri: d?.model ? d.model.uri.toString() : null, selections: d?.model ? (ed.getSelections() || []).map((s) => ({ startLineNumber: s.startLineNumber, startColumn: s.startColumn, endLineNumber: s.endLineNumber, endColumn: s.endColumn })) : [] });
}, 100);
const changeTimers = new Map();
function onDocChanged(d) {
  if (!mirrored.has(d.id)) return;
  clearTimeout(changeTimers.get(d.id));
  changeTimers.set(d.id, setTimeout(() => { changeTimers.delete(d.id); if (!d.model.isDisposed() && mirrored.has(d.id)) invoke('ext:docEvent', 'docChange', docPayload(d.model)); }, 250));
}
function fireLanguage(lang) { if (!lang || firedLanguages.has(lang)) return; firedLanguages.add(lang); invoke('ext:activate', 'onLanguage:' + lang).catch(() => firedLanguages.delete(lang)); }

// ------------------------------------------------------------------ sidebar view
function renderView(body) {
  if (!list.length) body.append(el('div', { class: 'pad muted' }, 'No extensions installed.'));
  for (const x of list) {
    const status = !x.enabled ? 'disabled' : x.hasCode ? STATE_LABEL[x.state] : x.state === 'invalid' ? 'invalid' : 'enabled';
    const row = el('div', { class: 'row-item ext-row' + (selected === x.id ? ' selected' : ''), 'data-ext': x.id, title: x.description || x.id, tabindex: '0', onclick: () => { selected = selected === x.id ? null : x.id; refreshView('extensions'); } },
      el('span', { class: 'label' }, x.displayName), el('span', { class: 'desc' }, `${x.version} · ${x.publisher}`),
      x.update ? el('span', { class: 'badge mkt-update', title: `Version ${x.update} is in the marketplace` }, `update ${x.update}`) : null,
      el('span', { class: `badge ext-state ext-${!x.enabled ? 'disabled' : x.state}` }, status));
    body.append(row);
    if (selected === x.id) body.append(details(x));
  }
  body.append(el('div', { class: 'btn-row' }, el('button', { class: 'btn', onclick: () => registry.run('extensions.installFromFolder') }, 'Install from Folder…'), el('button', { class: 'btn', onclick: () => registry.run('extensions.installFromZip') }, 'Install from .zip…')));
  body.append(el('div', { class: 'pad muted small' }, 'Install extensions you trust from the Marketplace tab, a folder or a .zip file. See docs/EXTENSIONS.md to write your own.'));
}

// ------------------------------------------------------------------ marketplace (a JSON index on GitHub, no server)
const RISKY = new Set(['process.spawn', 'network']);
async function loadMarket(refresh = false) {
  if (marketBusy) return; marketBusy = true; marketError = null; refreshView('extensions');
  try {
    market = await invoke('ext:marketplace', refresh ? { refresh: true } : {}); list = await invoke('ext:list');
    for (const w of market.warnings) log(`[marketplace] skipped ${w}`);
  }
  catch (e) { marketError = cleanError(e).message; }
  finally { marketBusy = false; refreshView('extensions'); }
}
async function installFromMarket(id) {
  if (marketInstalling.has(id)) return null;
  marketInstalling.add(id); refreshView('extensions');
  try {
    let info;
    try { info = await invoke('ext:marketplaceInstall', id); } catch (e) { return report(cleanError(e)); }
    return await confirmAndInstall(info);
  } finally { marketInstalling.delete(id); if (market) await loadMarket(); }
}
function matchesQuery(e, q) {
  if (!q) return true;
  const hay = `${e.name} ${e.id} ${e.publisher} ${e.description}`.toLowerCase();
  return q.toLowerCase().split(/\s+/).filter(Boolean).every((w) => hay.includes(w));
}
function marketCard(e) {
  const busy = marketInstalling.has(e.id);
  const action = !e.compatible
    ? el('span', { class: 'muted small', title: `Requires TextMason ${e.engine}` }, `Needs TextMason ${e.engine}`)
    : e.update ? el('button', { class: 'btn small primary', disabled: busy, onclick: () => installFromMarket(e.id) }, busy ? 'Updating…' : `Update to ${e.version}`)
    : e.installed ? el('span', { class: 'badge mkt-installed' }, 'Installed')
    : el('button', { class: 'btn small primary', disabled: busy, onclick: () => installFromMarket(e.id) }, busy ? 'Installing…' : 'Install');
  const perms = e.permissions.length
    ? el('div', { class: 'mkt-perms' }, e.permissions.map((p) => el('span', { class: 'badge' + (RISKY.has(p.id) ? ' risky' : ''), title: p.description || p.id }, p.id)))
    : el('div', { class: 'muted small' }, 'No special permissions');
  return el('div', { class: 'mkt-card', 'data-mkt': e.id },
    el('div', { class: 'mkt-head' }, el('b', { class: 'mkt-name' }, e.name), el('span', { class: 'muted small' }, ` ${e.version}`), el('span', { class: 'spacer' }), action),
    el('div', { class: 'muted small' }, `${e.publisher}${e.installed ? ` · installed ${e.installed}` : ''}`),
    e.description ? el('div', { class: 'mkt-desc' }, e.description) : null,
    perms,
    el('div', { class: 'small' }, el('a', { href: '#', onclick: (ev) => { ev.preventDefault(); invoke('shell:openExternal', e.homepage).catch(() => toast(e.homepage, 'info')); } }, 'Homepage')));
}
function renderMarketCards(box) {
  box.innerHTML = '';
  const shown = (market?.extensions || []).filter((e) => matchesQuery(e, marketQuery));
  if (!shown.length) box.append(el('div', { class: 'pad muted' }, marketQuery ? 'No extension matches the search.' : 'The marketplace lists no extensions yet.'));
  for (const e of shown) box.append(marketCard(e));
}
function renderMarket(body) {
  const cards = el('div', { class: 'mkt-cards' });
  body.append(el('div', { class: 'mkt-bar' },
    el('input', { class: 'input', type: 'search', placeholder: 'Search the marketplace', 'aria-label': 'Search the marketplace', value: marketQuery,
      oninput: (ev) => { marketQuery = ev.target.value; renderMarketCards(cards); } }),
    el('button', { class: 'btn small', title: 'Fetch the index again', disabled: marketBusy, onclick: () => loadMarket(true) }, 'Refresh')));
  if (marketBusy && !market) { body.append(el('div', { class: 'pad muted' }, 'Loading the marketplace…')); return; }
  if (marketError) body.append(el('div', { class: 'pad small mkt-error' }, marketError));
  if (!market) return;
  const when = market.fetchedAt ? new Date(market.fetchedAt).toLocaleString() : '';
  if (market.offline) body.append(el('div', { class: 'pad small mkt-error' }, `Offline: showing the list from ${when}. ${market.error || ''}`));
  body.append(cards); renderMarketCards(cards);
  body.append(el('div', { class: 'pad muted small', title: market.url }, `Index: ${market.url}${when && !market.offline ? ` · updated ${when}` : ''}. Change it with the setting extensions.marketplaceUrl.`));
}
function renderTabs(body) {
  const t = (id, label) => el('button', { class: 'mkt-tab' + (tab === id ? ' active' : ''), role: 'tab', 'aria-selected': String(tab === id),
    onclick: () => { tab = id; if (id === 'marketplace' && !market && !marketBusy) loadMarket(); else refreshView('extensions'); } }, label);
  const updates = list.filter((x) => x.update).length;
  body.append(el('div', { class: 'mkt-tabs', role: 'tablist' }, t('installed', updates ? `Installed (${updates} update${updates > 1 ? 's' : ''})` : 'Installed'), t('marketplace', 'Marketplace')));
  if (tab === 'marketplace') renderMarket(body); else renderView(body);
}
function details(x) {
  const c = x.contributes; const lines = [];
  if (c) {
    if (c.commands.length) lines.push(['Commands', c.commands.map((k) => `${k.title} (${k.id})`).join(', ')]);
    if (c.keybindings.length) lines.push(['Keys', c.keybindings.map((k) => `${k.key} → ${k.command}`).join(', ')]);
    if (c.languages.length) lines.push(['Languages', c.languages.map((l) => `${l.id} ${l.extensions.join(' ')}`).join(', ')]);
    if (c.grammars.length) lines.push(['Grammars', c.grammars.map((g) => `${g.language} (${g.format})`).join(', ')]);
    if (c.snippets.length) lines.push(['Snippets', c.snippets.map((s) => s.language).join(', ')]);
    if (c.themes.length) lines.push(['Themes', c.themes.map((t) => t.label).join(', ')]);
    if (c.settings.length) lines.push(['Settings', c.settings.map((s) => s.key).join(', ')]);
  }
  lines.push(['Permissions', x.permissions.map((p) => p.id).join(', ') || 'none']);
  if (x.hasCode) lines.push(['Activation', `${x.activationEvents.join(', ') || 'never'} · ${STATE_LABEL[x.state]}`]);
  if (x.error) lines.push(['Error', x.error]);
  if (x.warnings?.length) lines.push(['Warnings', x.warnings.join('; ')]);
  lines.push(['Folder', x.dir]);
  return el('div', { class: 'ext-details small' },
    x.description ? el('div', { class: 'muted' }, x.description) : null,
    ...lines.map(([k, v]) => el('div', {}, el('b', {}, k + ': '), v)),
    el('div', { class: 'btn-row' },
      x.update ? el('button', { class: 'btn small primary', onclick: (e) => { e.stopPropagation(); installFromMarket(x.id); } }, `Update to ${x.update}`) : null,
      x.state === 'invalid' ? null : el('button', { class: 'btn small', onclick: (e) => { e.stopPropagation(); registry.run(x.enabled ? 'extensions.disable' : 'extensions.enable', x.id); } }, x.enabled ? 'Disable' : 'Enable'),
      el('button', { class: 'btn small', onclick: (e) => { e.stopPropagation(); registry.run('extensions.uninstall', x.id); } }, 'Uninstall'),
      el('button', { class: 'btn small', onclick: (e) => { e.stopPropagation(); showOutput('Extensions'); } }, 'Output')));
}
function installActivityButton() {
  const bar = document.getElementById('activitybar');
  const btn = el('button', { 'data-view': 'extensions', title: 'Extensions', 'aria-label': 'Extensions', html: ICON, onclick: () => (btn.classList.contains('active') ? registry.run('view.toggleSidebar') : registry.run('view.extensions')) });
  bar.insertBefore(btn, bar.querySelector('.spacer'));
}

// ------------------------------------------------------------------ install
export function installExtensions() {
  installOutputTab(); installActivityButton();
  registerView('extensions', 'Extensions', renderTabs, () => [
    { icon: 'folder', title: 'Install from Folder…', run: () => registry.run('extensions.installFromFolder') },
    { icon: 'plus', title: 'Install from .zip…', run: () => registry.run('extensions.installFromZip') },
    { icon: 'refresh', title: 'Reload Extensions', run: () => registry.run('extensions.reload') },
  ]);
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Extensions' });
  R('view.extensions', 'Show Extensions', () => import('../app.mjs').then((a) => a.revealView('extensions')));
  R('extensions.installFromFolder', 'Install from Folder…', (arg) => installFrom('folder', arg));
  R('extensions.installFromZip', 'Install from .zip…', (arg) => installFrom('zip', arg));
  R('extensions.uninstall', 'Uninstall Extension…', (arg) => manage((id) => invoke('ext:uninstall', id).then(() => { if (selected === id) selected = null; toast(`Uninstalled ${id}`, 'ok'); }), arg, () => true, 'Uninstall which extension?'));
  R('extensions.enable', 'Enable Extension…', (arg) => manage((id) => invoke('ext:setEnabled', id, true), arg, (x) => !x.enabled && x.state !== 'invalid', 'Enable which extension?'));
  R('extensions.disable', 'Disable Extension…', (arg) => manage((id) => invoke('ext:setEnabled', id, false), arg, (x) => x.enabled, 'Disable which extension?'));
  R('extensions.marketplace', 'Browse Marketplace', () => { tab = 'marketplace'; return import('../app.mjs').then((a) => a.revealView('extensions')).then(() => loadMarket()); });
  R('extensions.marketplaceInstall', 'Install from Marketplace…', async (arg) => {
    let id = typeof arg === 'string' ? arg : arg?.id;
    if (!id) {
      try { market = await invoke('ext:marketplace', {}); } catch (e) { return report(cleanError(e)); }
      const p = await quickPick(market.extensions.filter((e) => e.compatible && (!e.installed || e.update)).map((e) => ({ label: e.name, description: `${e.id} ${e.version}`, detail: e.description, id: e.id })), { placeholder: 'Install which extension?', matchOnDescription: true });
      id = p?.id; if (!id) return null;
    }
    return installFromMarket(id);
  });
  R('extensions.reload', 'Reload Extensions', () => invoke('ext:reload').catch((e) => report(cleanError(e))));
  R('extensions.showOutput', 'Show Extension Output', () => showOutput('Extensions'));
  R('extensions.colorTheme', 'Color Theme from Extension…', async () => {
    const themes = contrib?.themes || []; if (!themes.length) return toast('No installed extension contributes a color theme.', 'info');
    const p = await quickPick(themes.map((t) => ({ label: t.label, description: t.extension, id: t.id })), { placeholder: 'Select color theme' }); if (p) saveSettings({ 'workbench.theme': p.id });
  });

  on('ext:event', onEvent);
  emitter.on('store:reload:keybindings', applyKeys);
  emitter.on('folder', (p) => invoke('ext:setWorkspace', p || null).catch((e) => log(`[error] ${e.message}`)));
  emitter.on('settings', debounce(() => invoke('ext:configChanged'), 300));
  emitter.on('active', (d) => { if (d?.model) fireLanguage(d.model.getLanguageId()); sendActive(); });
  emitter.on('selection', () => sendActive());
  emitter.on('doc:opened', (d) => { if (d.model) fireLanguage(d.model.getLanguageId()); mirror(d); });
  emitter.on('doc:changed', onDocChanged);
  emitter.on('doc:saved', (d) => { if (mirrored.has(d.id)) invoke('ext:docEvent', 'docSave', { uri: d.model.uri.toString() }); });
  emitter.on('doc:closed', (d) => { if (mirrored.delete(d.id)) invoke('ext:docEvent', 'docClose', { uri: d.model.uri.toString() }); });
  emitter.on('doc:modelReplaced', (d, old) => { if (mirrored.delete(d.id)) { invoke('ext:docEvent', 'docClose', { uri: old.uri.toString() }); mirror(d); } });
  monaco.editor.onDidChangeModelLanguage(({ model }) => {
    fireLanguage(model.getLanguageId());
    const d = wb.allTextDocs().find((x) => x.model === model); if (d && mirrored.has(d.id)) invoke('ext:docEvent', 'docChange', docPayload(model));
  });
  emitter.on('ready', async () => {
    try { await refresh(); await invoke('ext:activate', 'onStartup'); if (state.folder) await invoke('ext:setWorkspace', state.folder); for (const d of wb.allTextDocs()) fireLanguage(d.language); }
    catch (e) { log(`[error] could not load extensions: ${cleanError(e).message}`); }
  });
}
