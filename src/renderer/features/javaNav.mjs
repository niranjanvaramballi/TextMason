// Ctrl+Click / F12 navigation for Java (FR-L07a/b).
// Definition provider → indexer resolves → target "shadow" model is created so Monaco can peek on Ctrl+hover
// and the registered editor opener sends Ctrl+Click into a TextMason tab (see app.mjs).
import { invoke, on, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { toast } from '../ui.mjs';
import * as wb from '../workbench.mjs';
import { lspHandles } from './lsp.mjs';
/* global monaco */

const shadows = new Map(); // uri string -> model (LRU, max 20)
/** Model for a definition target that is not open, so Monaco can peek it (shared with the LSP bridge). */
export async function ensureModel(path, language = 'java') {
  const uri = monaco.Uri.file(path); let m = monaco.editor.getModel(uri);
  if (m) { if (shadows.has(uri.toString())) { shadows.delete(uri.toString()); shadows.set(uri.toString(), m); } return m; }
  const text = await invoke('fs:readText', path).catch(() => null); if (text == null) return null;
  m = monaco.editor.getModel(uri) || monaco.editor.createModel(text, language, uri);
  shadows.set(uri.toString(), m);
  while (shadows.size > 20) { const [k, old] = shadows.entries().next().value; shadows.delete(k); if (!wb.groups.some((g) => g.editor.getModel() === old) && ![...wb.docs.values()].some((d) => d.model === old)) old.dispose(); }
  return m;
}
emitter.on('shadow:adopt', (uri) => shadows.delete(uri));

export function installJavaNav() {
  monaco.languages.registerDefinitionProvider('java', {
    async provideDefinition(model, position) {
      if (!state.settings['java.navigation.enabled'] || lspHandles(model, 'definitionProvider')) return null; // jdtls answers instead
      const w = model.getWordAtPosition(position); if (!w) return null;
      const line = model.getLineContent(position.lineNumber);
      const before = line.slice(0, w.startColumn - 1);
      const qm = before.match(/((?:[A-Za-z_$][\w$]*\s*\.\s*)*[A-Za-z_$][\w$]*)\s*\.\s*$/);
      const qualifier = qm ? qm[1].replace(/\s+/g, '') : null;
      const doc = [...wb.docs.values()].find((d) => d.model === model);
      const file = doc?.path || model.uri.fsPath || model.uri.toString();
      const offset = model.getOffsetAt({ lineNumber: position.lineNumber, column: w.startColumn });
      let res; try { res = await invoke('java.resolve', { file, src: model.getValue(), word: w.word, qualifier, offset }); } catch { return null; }
      const list = (res.results || []).slice(0, 20);
      const locs = [];
      for (const r of list) {
        const m = r.file === file ? model : await ensureModel(r.file); if (!m) continue;
        const name = r.name || w.word; const col = r.column || 1;
        locs.push({ uri: m.uri, range: new monaco.Range(r.line, col, r.line, col + name.length) });
      }
      return locs;
    },
  });
  // index lifecycle
  let indexId = null;
  // The index can finish before invoke('java.index') returns its id (small folders, fast back end): keep events for
  // unknown ids briefly and replay them once the id is known.
  const early = new Map();
  const onJava = (m) => {
    if (m.id !== indexId) { if (indexId === null || m.id > indexId) { early.set(m.id, [...(early.get(m.id) || []), m]); if (early.size > 8) early.delete(early.keys().next().value); } return; }
    if (m.type === 'progress') { state.javaIndexing = true; state.javaIndexed = m.files; }
    if (m.type === 'done') { state.javaIndexing = false; state.javaIndexed = m.files; if (m.files && !silentNext) toast(`Java index ready: ${m.files} file(s) in ${(m.ms / 1000).toFixed(1)} s`, 'ok', { timeout: 2500 }); }
    emitter.emit('status');
  };
  on('java:event', onJava);
  let silentNext = false;
  registry.register('java.reindex', { title: 'Rebuild Java Index', category: 'Java', run: async (args) => {
    if (!state.folder) return args?.silent ? null : toast('Open a folder containing Java sources first.', 'err');
    silentNext = !!args?.silent; state.javaIndexing = true; emitter.emit('status'); indexId = await invoke('java.index', state.folder); const missed = early.get(indexId) || []; early.clear(); missed.forEach(onJava);
  } });
  registry.register('java.gotoClass', { title: 'Go to Java Class…', category: 'Java', run: async () => {
    const { inputBox, quickPick } = await import('../ui.mjs');
    const name = await inputBox({ placeholder: 'Class name (simple or fully qualified)' }); if (!name) return;
    const res = await invoke('java.resolve', { file: '/__none__.java', src: '', word: name.split('.').pop(), qualifier: name.includes('.') ? name.split('.').slice(0, -1).join('.') : null, offset: 0 });
    const list = res.results || []; if (!list.length) return toast(`No class “${name}” in the workspace index`, 'err');
    const pick = list.length === 1 ? list[0] : (await quickPick(list.map((r) => ({ label: r.qualified || r.name, description: (r.package ? r.package + ' · ' : '') + r.file, r })), { placeholder: 'Several matches' }))?.r;
    if (pick) { (await import('../app.mjs')).pushNav(); wb.openAndShow(pick.file, { position: { lineNumber: pick.line, column: pick.column || 1 } }); }
  } });
  // keep index fresh with unsaved buffers (300 ms debounce) and saves
  const pushBuffer = debounce((d) => { if (d.path && d.language === 'java' && d.model && !d.model.isDisposed()) invoke('java.update', d.path, d.model.getValue()); }, 300);
  emitter.on('doc:changed', (d) => { if (d.language === 'java') pushBuffer(d); });
  emitter.on('doc:saved', (d) => { if (d.language === 'java') invoke('java.update', d.path, d.model.getValue()); });
}
