// Language Server Protocol bridge (renderer): document sync, Monaco providers, diagnostics and Problems,
// rename / workspace edits, status bar and log. The servers themselves run in the main process (src/main/lsp.mjs).
import { invoke, on, el, debounce, basename, relPath } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { toast, quickPick, inputBox, ask } from '../ui.mjs';
import { results, addResultFile, showPanel, output, openAt } from './panel.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { detectLanguage } from './languages.mjs';
import { ensureModel } from './javaNav.mjs';
import { outline } from '/core/outline.mjs';
import * as L from '/core/lspProtocol.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const servers = new Map(); // server key -> latest state event (name, state, root, languages, capabilities, registrations)
const tracked = new Map(); // doc id -> { path, key, model, sub }
const diagnostics = new Map(); // file path -> LSP Diagnostic[]
const diagnosticOwner = new Map(); // file path -> server key
const providers = new Map(); // Monaco language id -> IDisposable[]
const progress = new Map(); // server key -> text
const logLines = []; let logHead = null; let tokenSeq = 0;
const APPLY_ACTION = 'textmason.lsp.applyCodeAction';

// ------------------------------------------------------------------ lookups
const range = (r) => monaco.Range.lift(L.fromLspRange(r));
const toUri = (u) => { const p = monaco.Uri.parse(u); return p.scheme === 'file' ? monaco.Uri.file(p.fsPath) : null; };
const docOf = (model) => [...wb.docs.values()].find((d) => d.model === model && tracked.has(d.id));
function serverFor(model) {
  const d = docOf(model); const t = d && tracked.get(d.id); const s = t && servers.get(t.key);
  return s?.state === 'ready' ? { doc: d, server: s, path: t.path } : null;
}
const can = (s, cap, method) => !!(s.capabilities?.[cap] || (method && s.registrations?.includes(method)));
/** True when a ready language server provides `cap` for this model (used by Java navigation to defer to jdtls). */
export const lspHandles = (model, cap) => { const r = serverFor(model); return !!r && can(r.server, cap); };

// Document changes must reach the server in order and before any request about the new text. Separate invoke() calls
// are not ordered by every shell (Tauri runs them concurrently), so changes are sent one after another and requests
// wait for the changes queued before them.
let changes = Promise.resolve();
const sendChange = (params) => (changes = changes.then(() => invoke('lsp:change', params)).catch(() => {}));

async function request(model, method, params, token) {
  await changes;
  const r = serverFor(model); if (!r) return null;
  const id = ++tokenSeq;
  const sub = token?.onCancellationRequested(() => invoke('lsp:cancel', id).catch(() => {}));
  try { return await invoke('lsp:request', r.path, method, params, id); }
  catch (e) { if (!/cancel/i.test(e.message)) log([`[${r.server.name}] ${method} failed: ${e.message}`]); return null; }
  finally { sub?.dispose(); }
}
const markdown = (d) => { if (d == null) return undefined; if (typeof d === 'string') return d; return { value: L.toMarkdown(d).join('\n\n') }; };
const toEdit = (e) => ({ range: range(e.range), text: e.newText });
const toMarker = (g) => ({ ...L.fromLspRange(g.range), severity: L.markerSeverity(g.severity), message: g.message, source: g.source, code: g.code == null ? undefined : String(g.code?.value ?? g.code), tags: g.tags });

// ------------------------------------------------------------------ document sync
async function openDoc(d) {
  if (d.kind !== 'text' || !d.path || !d.model || d.store || state.settings['lsp.enabled'] === false) return;
  const model = d.model; const version = model.getVersionId();
  const info = await invoke('lsp:open', { path: d.path, languageId: model.getLanguageId(), text: model.getValue(), version, folder: state.folder || undefined }).catch(() => null);
  if (wb.docs.get(d.id) !== d || d.model !== model || model.isDisposed()) { if (info) invoke('lsp:close', d.path).catch(() => {}); return; } // closed while opening
  const prev = tracked.get(d.id);
  if (!info) { if (prev) { prev.sub.dispose(); tracked.delete(d.id); } if (expected.delete(model.getLanguageId())) updateProviders(); updateStatus(); return; }
  const sub = prev?.model === model ? prev.sub : model.onDidChangeLanguage(() => openDoc(d));
  if (prev && prev.model !== model) prev.sub.dispose();
  tracked.set(d.id, { path: d.path, key: info.key, model, sub });
  if (model.getVersionId() !== version) sendChange({ path: d.path, version: model.getVersionId(), changes: [{ text: model.getValue() }] }); // typed while opening
  // The server may already have reported a newer state (ready) while lsp:open was returning: keep that one.
  if (!servers.has(info.key)) onState(info); else { updateProviders(); updateStatus(); }
  setMarkers(d.path);
}
function closeDoc(d) {
  const t = tracked.get(d.id);
  if (t) { t.sub.dispose(); tracked.delete(d.id); }
  const p = t?.path || d.path; if (p) invoke('lsp:close', p).catch(() => {}); // also cancels an open that is still starting
  updateStatus();
}
function onChange(d, e) {
  const t = tracked.get(d.id); if (!t || !e?.changes?.length) return;
  sendChange({ path: t.path, version: e.versionId, changes: e.changes.map((c) => ({ range: L.toLspRange(c.range), text: c.text })) });
}

// ------------------------------------------------------------------ events from the main process
function onState(e) {
  if (e.state === 'stopped' || (e.state === 'error' && !/restarting/.test(e.detail))) e.languages.forEach((l) => expected.delete(l));
  if (e.state === 'stopped') {
    servers.delete(e.key); progress.delete(e.key);
    for (const [path, key] of diagnosticOwner) if (key === e.key) onDiagnostics({ path, key, diagnostics: [] });
    for (const [id, t] of tracked) if (t.key === e.key) { t.sub.dispose(); tracked.delete(id); }
  } else servers.set(e.key, e);
  updateProviders(); updateStatus();
}
function onDiagnostics({ path, key, diagnostics: list }) {
  if (list.length) { diagnostics.set(path, list); diagnosticOwner.set(path, key); } else { diagnostics.delete(path); diagnosticOwner.delete(path); }
  setMarkers(path); updateStatus();
}
function setMarkers(path) {
  const model = wb.findDocByPath(path)?.model || monaco.editor.getModel(monaco.Uri.file(path)); if (!model || model.isDisposed()) return;
  monaco.editor.setModelMarkers(model, 'lsp', (diagnostics.get(path) || []).map(toMarker));
}
function log(lines) {
  logLines.push(...lines); if (logLines.length > 5000) logLines.splice(0, logLines.length - 5000);
  if (logHead && output.el.firstChild === logHead) output.append(lines.join('\n'));
}
function onProgress({ key, value }) {
  if (value?.kind === 'end') progress.delete(key);
  else if (value) progress.set(key, [value.title ?? progress.get(key), value.message, value.percentage != null ? value.percentage + '%' : ''].filter(Boolean).join(' '));
  updateStatus();
}
async function onRequest({ id, name, method, params }) {
  let result = null;
  if (method === 'workspace/applyEdit') result = await applyWorkspaceEdit(params.edit);
  else result = await new Promise((resolve) => {
    toast(`${name}: ${params.message}`, params.type === 1 ? 'err' : 'info', { timeout: 30000, actions: (params.actions || []).map((a) => ({ label: a.title, run: () => resolve(a) })) });
    setTimeout(() => resolve(null), 30000);
  });
  invoke('lsp:respond', id, result);
}

// ------------------------------------------------------------------ workspace edits (rename, code actions, server applyEdit)
/**
 * Open documents get one undoable edit each; closed files are rewritten on disk keeping their encoding, BOM and EOL.
 * Edits a server sends on its own were already limited to the workspace by the main process; for edits the user
 * asked for (rename, quick fix) closed files outside the workspace need an explicit confirmation.
 */
export async function applyWorkspaceEdit(edit, { confirmOutside = false } = {}) {
  const failed = []; let files = 0;
  const entries = L.workspaceEditEntries(edit);
  if (confirmOutside) {
    const closed = entries.map((e) => toUri(e.uri)?.fsPath).filter((p) => p && !wb.findDocByPath(p));
    const outside = closed.length ? await invoke('lsp:outside', closed) : [];
    if (outside.length && (await ask('The language server also wants to change files outside the workspace:', ['Change These Files', 'Cancel'], { type: 'warning', detail: outside.join('\n'), cancelId: 1 })) !== 0) return { applied: false, files: 0, failureReason: 'cancelled' };
  }
  for (const { uri, edits } of entries) {
    const u = toUri(uri); if (!u) { failed.push(uri); continue; }
    const path = u.fsPath; const doc = wb.findDocByPath(path);
    try {
      if (doc?.model && !doc.model.isDisposed()) {
        if (doc.readOnly) throw new Error('read-only');
        doc.model.pushStackElement(); doc.model.pushEditOperations([], edits.map(toEdit), () => null); doc.model.pushStackElement();
      } else {
        const r = await invoke('fs:read', path, {});
        if (typeof r.text !== 'string' || !r.lossless) throw new Error('cannot be edited safely (binary, large or not cleanly decoded)');
        const text = L.applyTextEdits(r.text, edits);
        const w = await invoke('fs:write', path, text, { encoding: r.encoding, eol: r.eol, bom: r.bom !== false });
        if (!w.ok) throw new Error(w.message || w.error);
        const shadow = monaco.editor.getModel(u); if (shadow && !shadow.isDisposed()) shadow.setValue(text);
      }
      files++;
    } catch (e) { failed.push(`${basename(path)}: ${e.message}`); }
  }
  if (failed.length) toast(`Some edits were not applied: ${failed.join('; ')}`, 'err', { timeout: 8000 });
  return { applied: !failed.length, files, ...(failed.length ? { failureReason: failed.join('; ') } : {}) };
}

// ------------------------------------------------------------------ Monaco providers (only for languages with a ready server)
async function locations(model, method, cap, position, token, extra = {}) {
  const r = serverFor(model); if (!r || !can(r.server, cap, method)) return null;
  const res = await request(model, method, { position: L.toLspPosition(position), ...extra }, token); if (!res) return null;
  const list = (Array.isArray(res) ? res : [res]).map((l) => (l.targetUri ? { uri: l.targetUri, range: l.targetSelectionRange || l.targetRange } : l)).map((l) => ({ uri: toUri(l.uri), range: range(l.range) })).filter((l) => l.uri);
  const missing = [...new Set(list.map((l) => l.uri.toString()))].filter((u) => !monaco.editor.getModel(monaco.Uri.parse(u))).slice(0, 20);
  for (const u of missing) { const p = monaco.Uri.parse(u).fsPath; await ensureModel(p, detectLanguage(p)); } // Monaco peeks need a model
  return list;
}
function completionItem(model, it, defaults, fallback) {
  const span = (e) => (e.insert ? { insert: range(e.insert), replace: range(e.replace) } : range(e.range));
  const target = it.textEdit ? span(it.textEdit) : defaults.editRange ? span(defaults.editRange.insert ? defaults.editRange : { range: defaults.editRange }) : fallback;
  const K = monaco.languages.CompletionItemKind;
  return {
    label: it.labelDetails ? { label: it.label, detail: it.labelDetails.detail, description: it.labelDetails.description } : it.label,
    kind: K[L.COMPLETION_KINDS[(it.kind || 1) - 1]] ?? K.Text, detail: it.detail, documentation: markdown(it.documentation),
    // LSP 3.17: an item that uses the list's editRange carries its text in textEditText (TypeScript sends ".toUpperCase"
    // for a range that starts at the dot), so ignoring it would delete the dot.
    insertText: it.textEdit?.newText ?? (defaults.editRange ? it.textEditText : undefined) ?? it.insertText ?? it.label, range: target,
    insertTextRules: (it.insertTextFormat ?? defaults.insertTextFormat) === 2 ? monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet : undefined,
    sortText: it.sortText, filterText: it.filterText, preselect: it.preselect, commitCharacters: it.commitCharacters ?? defaults.commitCharacters,
    additionalTextEdits: it.additionalTextEdits?.map(toEdit), tags: it.deprecated || it.tags?.includes(1) ? [monaco.languages.CompletionItemTag.Deprecated] : undefined,
    lsp: it, model,
  };
}
function registerProviders(lang, list) {
  const M = monaco.languages; const union = (f) => [...new Set(list.flatMap((s) => f(s.capabilities || {}) || []))];
  const P = (pos) => ({ position: L.toLspPosition(pos) });
  return [
    M.registerCompletionItemProvider(lang, {
      triggerCharacters: union((c) => c.completionProvider?.triggerCharacters),
      async provideCompletionItems(model, position, context, token) {
        const r = serverFor(model); if (!r || !can(r.server, 'completionProvider', 'textDocument/completion')) return null;
        const res = await request(model, 'textDocument/completion', { ...P(position), context: { triggerKind: context.triggerKind + 1, triggerCharacter: context.triggerCharacter } }, token); if (!res) return null;
        const items = Array.isArray(res) ? res : res.items; const w = model.getWordUntilPosition(position);
        const fallback = new monaco.Range(position.lineNumber, w.startColumn, position.lineNumber, w.endColumn);
        return { incomplete: !!res.isIncomplete, suggestions: items.map((it) => completionItem(model, it, res.itemDefaults || {}, fallback)) };
      },
      async resolveCompletionItem(item, token) {
        const r = item.lsp && serverFor(item.model); if (!r?.server.capabilities.completionProvider?.resolveProvider) return item;
        const res = await request(item.model, 'completionItem/resolve', item.lsp, token); if (!res) return item;
        return { ...item, detail: res.detail ?? item.detail, documentation: markdown(res.documentation) ?? item.documentation, additionalTextEdits: res.additionalTextEdits?.map(toEdit) ?? item.additionalTextEdits };
      },
    }),
    M.registerHoverProvider(lang, { async provideHover(model, position, token) {
      if (!lspHandles(model, 'hoverProvider')) return null;
      const res = await request(model, 'textDocument/hover', P(position), token); const md = L.toMarkdown(res?.contents);
      return md.length ? { contents: md.map((value) => ({ value })), range: res.range && range(res.range) } : null;
    } }),
    M.registerSignatureHelpProvider(lang, {
      signatureHelpTriggerCharacters: union((c) => c.signatureHelpProvider?.triggerCharacters), signatureHelpRetriggerCharacters: union((c) => c.signatureHelpProvider?.retriggerCharacters),
      async provideSignatureHelp(model, position, token, context) {
        if (!lspHandles(model, 'signatureHelpProvider')) return null;
        const res = await request(model, 'textDocument/signatureHelp', { ...P(position), context: { triggerKind: context.triggerKind, triggerCharacter: context.triggerCharacter, isRetrigger: context.isRetrigger } }, token);
        if (!res?.signatures?.length) return null;
        return { value: { signatures: res.signatures.map((s) => ({ label: s.label, documentation: markdown(s.documentation), activeParameter: s.activeParameter, parameters: (s.parameters || []).map((p) => ({ label: p.label, documentation: markdown(p.documentation) })) })), activeSignature: res.activeSignature ?? 0, activeParameter: res.activeParameter ?? 0 }, dispose() {} };
      },
    }),
    M.registerDefinitionProvider(lang, { provideDefinition: (m, p, t) => locations(m, 'textDocument/definition', 'definitionProvider', p, t) }),
    M.registerDeclarationProvider(lang, { provideDeclaration: (m, p, t) => locations(m, 'textDocument/declaration', 'declarationProvider', p, t) }),
    M.registerTypeDefinitionProvider(lang, { provideTypeDefinition: (m, p, t) => locations(m, 'textDocument/typeDefinition', 'typeDefinitionProvider', p, t) }),
    M.registerImplementationProvider(lang, { provideImplementation: (m, p, t) => locations(m, 'textDocument/implementation', 'implementationProvider', p, t) }),
    M.registerReferenceProvider(lang, { provideReferences: (m, p, ctx, t) => locations(m, 'textDocument/references', 'referencesProvider', p, t, { context: { includeDeclaration: ctx.includeDeclaration } }) }),
    M.registerDocumentHighlightProvider(lang, { async provideDocumentHighlights(model, position, token) {
      if (!lspHandles(model, 'documentHighlightProvider')) return null;
      return (await request(model, 'textDocument/documentHighlight', P(position), token))?.map((h) => ({ range: range(h.range), kind: (h.kind || 1) - 1 })) ?? null;
    } }),
    M.registerDocumentSymbolProvider(lang, { async provideDocumentSymbols(model, token) {
      if (!lspHandles(model, 'documentSymbolProvider')) return null;
      const conv = (s) => ({ name: s.name, detail: s.detail || '', kind: s.kind - 1, tags: [], containerName: s.containerName, range: range(s.range || s.location.range), selectionRange: range(s.selectionRange || s.range || s.location.range), children: s.children?.map(conv) });
      return (await request(model, 'textDocument/documentSymbol', {}, token))?.map(conv) ?? null;
    } }),
    M.registerDocumentFormattingEditProvider(lang, { async provideDocumentFormattingEdits(model, o, token) {
      if (!lspHandles(model, 'documentFormattingProvider')) return null;
      return (await request(model, 'textDocument/formatting', { options: { tabSize: o.tabSize, insertSpaces: o.insertSpaces } }, token))?.map(toEdit) ?? null;
    } }),
    M.registerDocumentRangeFormattingEditProvider(lang, { async provideDocumentRangeFormattingEdits(model, rng, o, token) {
      if (!lspHandles(model, 'documentRangeFormattingProvider')) return null;
      return (await request(model, 'textDocument/rangeFormatting', { range: L.toLspRange(rng), options: { tabSize: o.tabSize, insertSpaces: o.insertSpaces } }, token))?.map(toEdit) ?? null;
    } }),
    M.registerCodeActionProvider(lang, { async provideCodeActions(model, rng, context, token) {
      const r = serverFor(model); if (!r || !can(r.server, 'codeActionProvider')) return null;
      const diags = (diagnostics.get(r.path) || []).filter((g) => monaco.Range.areIntersectingOrTouching(range(g.range), rng));
      const res = await request(model, 'textDocument/codeAction', { range: L.toLspRange(rng), context: { diagnostics: diags, only: context.only ? [context.only] : undefined, triggerKind: context.trigger } }, token);
      const actions = (res || []).map((a) => ({ title: a.title, kind: a.kind, isPreferred: a.isPreferred, disabled: a.disabled?.reason, diagnostics: a.diagnostics?.map(toMarker), command: { id: APPLY_ACTION, title: a.title, arguments: [r.path, a] } }));
      return { actions, dispose() {} };
    } }),
  ];
}
async function runCodeAction(path, action) {
  const model = wb.findDocByPath(path)?.model; const r = model && serverFor(model); if (!r) return;
  const exec = (c) => request(model, 'workspace/executeCommand', { command: c.command, arguments: c.arguments });
  if (typeof action.command === 'string') return exec(action);
  let a = action;
  if (!a.edit && r.server.capabilities.codeActionProvider?.resolveProvider) a = (await request(model, 'codeAction/resolve', a)) || a;
  if (a.edit) await applyWorkspaceEdit(a.edit, { confirmOutside: true });
  if (a.command) await exec(a.command);
}

// Monaco's own language services (TS/JS, JSON, CSS, HTML) are switched off while a server covers the language,
// so squiggles, completions and hovers are not shown twice. Syntax colouring stays.
const BUILTIN_FEATURES = ['completionItems', 'hovers', 'documentSymbols', 'definitions', 'references', 'documentHighlights', 'rename', 'diagnostics', 'documentFormattingEdits', 'documentRangeFormattingEdits', 'signatureHelp', 'onTypeFormattingEdits', 'codeActions', 'inlayHints'];
const savedModes = new Map();
const expected = new Set(); // languages whose server is installed: built-ins stay off from the start, so their worker never races the switch
function builtinDefaults(lang) {
  const ts = monaco.typescript || monaco.languages.typescript;
  return { typescript: ts?.typescriptDefaults, javascript: ts?.javascriptDefaults, json: monaco.json?.jsonDefaults, css: monaco.css?.cssDefaults, scss: monaco.css?.scssDefaults, less: monaco.css?.lessDefaults, html: monaco.html?.htmlDefaults }[lang];
}
// A validation the built-in worker started before the switch can still publish markers afterwards: drop them as they come.
let builtinMarkerGuard = null;
function guardBuiltinMarkers() {
  builtinMarkerGuard ??= monaco.editor.onDidChangeMarkers((uris) => {
    for (const lang of savedModes.keys()) for (const uri of uris) {
      if (!monaco.editor.getModelMarkers({ owner: lang, resource: uri }).length) continue;
      const m = monaco.editor.getModel(uri); if (m) monaco.editor.setModelMarkers(m, lang, []);
    }
  });
}
function setBuiltin(lang, lspActive) {
  const d = builtinDefaults(lang); if (!d?.setModeConfiguration) return;
  if (lspActive) guardBuiltinMarkers();
  if (lspActive && !savedModes.has(lang)) { savedModes.set(lang, d.modeConfiguration); d.setModeConfiguration({ ...d.modeConfiguration, ...Object.fromEntries(BUILTIN_FEATURES.filter((k) => k in d.modeConfiguration).map((k) => [k, false])) });
    for (const m of monaco.editor.getModels()) monaco.editor.setModelMarkers(m, lang, []); // the built-in checker leaves its last markers behind
  }
  else if (!lspActive && savedModes.has(lang)) { d.setModeConfiguration(savedModes.get(lang)); savedModes.delete(lang); }
}
function updateProviders() {
  const active = new Map();
  for (const s of servers.values()) if (s.state === 'ready') for (const l of s.languages) active.set(l, [...(active.get(l) || []), s]);
  for (const [lang, list] of providers) if (!active.has(lang)) { list.forEach((p) => p.dispose()); providers.delete(lang); }
  for (const [lang, list] of active) if (!providers.has(lang)) providers.set(lang, registerProviders(lang, list));
  const covered = new Set(expected);
  for (const s of servers.values()) if (s.state !== 'error' || /restarting/.test(s.detail)) s.languages.forEach((l) => covered.add(l));
  for (const lang of ['typescript', 'javascript', 'json', 'css', 'scss', 'less', 'html']) setBuiltin(lang, covered.has(lang));
}

// ------------------------------------------------------------------ commands
async function findReferences() {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  const r = serverFor(m);
  if (!r || !can(r.server, 'referencesProvider')) { ed.focus(); return ed.trigger('textmason', 'editor.action.goToReferences'); }
  const word = m.getWordAtPosition(ed.getPosition())?.word || 'symbol';
  const res = await request(m, 'textDocument/references', { position: L.toLspPosition(ed.getPosition()), context: { includeDeclaration: true } });
  const byFile = new Map();
  for (const l of res || []) { const u = toUri(l.uri); if (u) byFile.set(u.fsPath, [...(byFile.get(u.fsPath) || []), l.range]); }
  results.clear(); results.header(`${(res || []).length} reference(s) to ${word} in ${byFile.size} file(s)`);
  for (const [file, ranges] of byFile) {
    const open = monaco.editor.getModel(monaco.Uri.file(file));
    const lines = open ? open.getLinesContent() : ((await invoke('fs:readText', file).catch(() => null)) || '').split(/\r\n|\r|\n/);
    addResultFile(file, ranges.map((g) => ({ line: g.start.line + 1, column: g.start.character + 1, length: g.end.line === g.start.line ? g.end.character - g.start.character : 0, text: lines[g.start.line] || '' })));
  }
  showPanel('results');
}
async function rename() {
  const ed = wb.activeEditor(); const m = ed?.getModel(); const r = m && serverFor(m);
  if (!r || !can(r.server, 'renameProvider')) return registry.run('bookmark.next'); // F2 keeps its bookmark meaning elsewhere
  const pos = ed.getPosition(); let current = m.getWordAtPosition(pos)?.word;
  if (r.server.capabilities.renameProvider?.prepareProvider) {
    const prep = await request(m, 'textDocument/prepareRename', { position: L.toLspPosition(pos) });
    if (!prep) return toast('This symbol cannot be renamed.', 'err');
    current = prep.placeholder ?? (prep.start || prep.range ? m.getValueInRange(range(prep.range || prep)) : current);
  }
  if (!current) return;
  const newName = await inputBox({ placeholder: `Rename ${current} to…`, value: current }); ed.focus();
  if (!newName || newName === current) return;
  const edit = await request(m, 'textDocument/rename', { position: L.toLspPosition(pos), newName });
  if (!edit) return toast(`${r.server.name} could not rename ${current}.`, 'err');
  const res = await applyWorkspaceEdit(edit, { confirmOutside: true });
  if (res.applied) toast(`Renamed ${current} → ${newName} in ${res.files} file(s)`, 'ok', { timeout: 2500 });
}
async function documentSymbols(model) {
  if (!lspHandles(model, 'documentSymbolProvider')) return null;
  const res = await request(model, 'textDocument/documentSymbol', {});
  return res ? L.flattenSymbols(res) : null;
}
function showLog() { showPanel('output'); output.clear('Language Servers'); logHead = output.el.firstChild; if (logLines.length) output.append(logLines.join('\n')); }
function showProblems() {
  const files = [...diagnostics].sort(([a], [b]) => a.localeCompare(b));
  const [errors, warnings] = counts();
  results.clear(); results.header(files.length ? `Problems: ${errors} error(s), ${warnings} warning(s), ${files.length} file(s)` : 'No problems reported by language servers.');
  for (const [file, list] of files) addResultFile(file, [...list].sort((a, b) => a.range.start.line - b.range.start.line).map((g) => ({ line: g.range.start.line + 1, column: g.range.start.character + 1, length: 0, offsetInText: 0, text: `${L.SEVERITY_NAMES[g.severity || 1]}: ${g.message}${g.source ? ` (${g.source})` : ''}` })));
  showPanel('results');
}
const counts = () => { let e = 0, w = 0; for (const list of diagnostics.values()) for (const g of list) { if ((g.severity || 1) === 1) e++; else if (g.severity === 2) w++; } return [e, w]; };
function activeServer() { const d = wb.activeDoc(); const t = d && tracked.get(d.id); return t ? servers.get(t.key) : null; }
async function serverActions() {
  const s = activeServer(); const d = wb.activeDoc();
  const items = [...(s ? [{ label: `Restart ${s.name}`, run: () => invoke('lsp:restart', s.key) }, { label: `Stop ${s.name}`, run: () => invoke('lsp:stop', s.key) }] : d?.path ? [{ label: 'Start language server for this file', run: () => openDoc(d) }] : []),
    { label: 'Show Language Servers log', run: showLog }, { label: 'Show Problems', run: showProblems }, { label: 'List language servers…', run: listServers }];
  const p = await quickPick(items, { placeholder: s ? `${s.name} (${s.state}) — ${s.root}` : 'Language servers' }); if (p) p.run();
}
async function listServers() {
  const { running, available } = await invoke('lsp:servers');
  const p = await quickPick([...running.map((s) => ({ label: `${s.name}: ${s.state}`, description: `${s.documents} document(s) · ${s.root}`, s })), ...available.map((c) => ({ label: c.id, description: `${c.languages.join(', ')} · ${c.path || `${c.command} not found on PATH`}` }))], { placeholder: 'Running and configured language servers (setting lsp.servers)', matchOnDescription: true });
  if (p?.s) invoke('lsp:restart', p.s.key);
}

// ------------------------------------------------------------------ status bar
let sbServer; let sbProblems;
function updateStatus() {
  if (!sbServer) return;
  const s = activeServer();
  sbServer.style.display = s ? '' : 'none';
  if (s) {
    sbServer.textContent = `{ } ${s.name}${s.state === 'ready' ? (progress.get(s.key) ? ` · ${progress.get(s.key)}` : '') : `: ${s.state}`}`;
    sbServer.classList.toggle('warn', s.state === 'error');
    sbServer.title = `Language server ${s.name} (${s.state})${s.detail ? ` — ${s.detail}` : ''}\n${s.root}\nClick for restart, stop and log`;
  }
  const [e, w] = counts();
  sbProblems.textContent = `⊗ ${e}  ⚠ ${w}`; sbProblems.style.display = servers.size || e || w ? '' : 'none';
}

// ------------------------------------------------------------------ Outline view and Go to Symbol use server symbols when available
function installSymbols() {
  let filter = ''; let seq = 0;
  registerView('outline', 'Outline / Function List', async (body) => {
    const mine = ++seq; const m = wb.activeDoc()?.model;
    const input = el('input', { class: 'input', placeholder: 'Filter symbols', value: filter, 'aria-label': 'Filter symbols' });
    const list = el('div');
    body.append(el('div', { class: 'field', style: { marginTop: '6px' } }, input), list);
    if (!m) { list.append(el('div', { class: 'pad muted' }, 'No document.')); return; }
    const lsp = await documentSymbols(m); if (mine !== seq) return;
    const syms = lsp ? lsp.map((s) => ({ ...s, indent: s.depth * 4 })) : outline(m.getValue(), m.getLanguageId()).map((s) => ({ ...s, column: 1 }));
    const render = () => {
      list.innerHTML = '';
      const f = filter.toLowerCase(); const shown = syms.filter((s) => !f || s.name.toLowerCase().includes(f));
      if (!shown.length) list.append(el('div', { class: 'pad muted small' }, syms.length ? 'No matches.' : `No symbol rules for “${m.getLanguageId()}”. Try Go to Symbol (Ctrl+K O).`));
      for (const s of shown) list.append(el('div', { class: 'row-item', style: { paddingLeft: 10 + Math.min(s.indent, 24) * 0.6 + 'px' }, onclick: () => { const ed = wb.activeEditor(); import('../app.mjs').then((a) => a.pushNav()); ed.setPosition({ lineNumber: s.line, column: s.column }); ed.revealLineInCenter(s.line); ed.focus(); } }, el('span', { class: 'label' }, s.name), el('span', { class: 'desc' }, `${s.kind} · ${s.line}`)));
    };
    input.addEventListener('input', () => { filter = input.value; render(); }); render();
  }, () => [{ icon: 'refresh', title: 'Refresh', run: () => refreshView('outline') }]);
  const plain = registry.get('nav.gotoSymbol');
  registry.register('nav.gotoSymbol', { ...plain, run: async (args) => {
    const ed = wb.activeEditor(); const m = ed?.getModel(); const syms = m && (await documentSymbols(m));
    if (!syms?.length) return plain.run(args);
    const p = await quickPick(syms.map((s) => ({ label: s.name, description: `${s.kind}${s.detail ? ' · ' + s.detail : ''} · line ${s.line}`, s })), { placeholder: 'Go to symbol' });
    if (p) { ed.setPosition({ lineNumber: p.s.line, column: p.s.column }); ed.revealLineInCenter(p.s.line); ed.focus(); }
  } });
}

export function installLsp() {
  const bar = document.getElementById('statusbar');
  sbServer = el('div', { class: 'sb click', role: 'button', tabindex: '0', onclick: serverActions });
  sbProblems = el('div', { class: 'sb click', role: 'button', tabindex: '0', title: 'Problems reported by language servers — click to list', onclick: showProblems });
  bar.append(sbServer, sbProblems);
  on('lsp:event', (e) => {
    if (e.type === 'state') onState(e);
    else if (e.type === 'diagnostics') onDiagnostics(e);
    else if (e.type === 'log') log(e.lines);
    else if (e.type === 'progress') onProgress(e);
    else if (e.type === 'request') onRequest(e);
    else if (e.type === 'message') toast(`${e.name}: ${e.text}`, e.level === 1 ? 'err' : 'info', { timeout: 6000 });
  });
  monaco.editor.registerCommand(APPLY_ACTION, (_accessor, path, action) => runCodeAction(path, action));
  emitter.on('doc:opened', openDoc);
  emitter.on('doc:changed', onChange);
  emitter.on('doc:saved', (d) => { const t = tracked.get(d.id); if (t) invoke('lsp:save', t.path).catch(() => {}); });
  emitter.on('doc:closed', closeDoc);
  emitter.on('doc:modelReplaced', (d) => { closeDoc(d); openDoc(d); }); // Save As moved the document
  emitter.on('active', updateStatus);
  const prime = async () => { expected.clear(); if (state.settings['lsp.enabled'] !== false) for (const c of (await invoke('lsp:servers')).available) if (c.path) c.languages.forEach((l) => expected.add(l)); updateProviders(); };
  prime();
  const reconfigure = debounce(async () => { await invoke('lsp:configure'); await prime(); for (const d of wb.allTextDocs()) if (!tracked.has(d.id)) openDoc(d); }, 500);
  emitter.on('settings', reconfigure);
  installSymbols();
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Language Servers' });
  R('lsp.rename', 'Rename Symbol', rename);
  R('lsp.references', 'Find All References', findReferences);
  R('lsp.workspaceSymbol', 'Go to Symbol in Workspace…', async () => {
    const p = await quickPick(async (q) => (await invoke('lsp:workspaceSymbol', q)).filter((s) => s.path).slice(0, 300).map((s) => ({ label: s.name, description: `${L.SYMBOL_KINDS[s.kind - 1] || ''} · ${relPath(state.folder, s.path)}`, s })), { placeholder: 'Symbol name (from running language servers)', dynamic: true });
    if (p) openAt(p.s.path, p.s.location.range.start.line + 1, p.s.location.range.start.character + 1);
  });
  R('lsp.showProblems', 'Show Problems', showProblems);
  R('lsp.showLog', 'Show Log', showLog);
  R('lsp.actions', 'Restart / Stop Server…', serverActions);
  R('lsp.servers', 'List Language Servers…', listServers);
  updateStatus();
}
