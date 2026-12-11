// Document classes (FR-TP-015): indentation, wrap, trimming, line ending and encoding by file name pattern.
// Configured in settings as "files.documentClasses". Values set by .editorconfig take precedence.
import { matchDocClass, classOptions } from '/core/docClass.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import * as wb from '../workbench.mjs';

const classOf = (doc) => matchDocClass(doc.path || doc.title, state.settings['files.documentClasses'], { ignoreCase: window.textmason.platform !== 'linux' });

function setClass(doc) {
  const c = classOf(doc); const o = classOptions(c);
  doc.docClass = c?.name || null; doc.classOpts = o;
  const ec = doc.editorconfig || {}; const model = {}; // .editorconfig values win over the class
  if (o.tabSize && !ec.indent_size && !ec.tab_width) { model.tabSize = o.tabSize; model.indentSize = o.tabSize; }
  if (o.insertSpaces != null && !ec.indent_style) model.insertSpaces = o.insertSpaces;
  if (Object.keys(model).length) doc.model.updateOptions(model);
  if (!doc.diskSize) { if (o.eol && !ec.end_of_line) doc.eol = o.eol; if (o.encoding && !ec.charset) doc.encoding = o.encoding; } // new files only
}
export function applyDocClass(doc) {
  if (doc.kind !== 'text' || !doc.model || doc.model.isDisposed()) return;
  setClass(doc); applyWrap();
}
// The class word wrap applies until the user toggles word wrap; block select mode keeps wrap off.
let userToggledWrap = false;
function applyWrap() {
  if (state.blockSelect) return;
  for (const g of wb.groups) {
    const d = wb.docs.get(g.active); if (d?.kind !== 'text' || !d.model || d.model.isDisposed()) continue;
    if (d.classOpts === undefined) setClass(d); // untitled documents are never "opened"
    g.editor.updateOptions({ wordWrap: (!userToggledWrap && d.classOpts.wordWrap) || state.settings['editor.wordWrap'] });
  }
}

export function installDocClasses() {
  emitter.on('active', applyWrap);
  emitter.on('doc:saved', (d) => { if ((classOf(d)?.name || null) !== d.docClass) applyDocClass(d); }); // Save As can change the class
  registry.onRun((id) => { if (id === 'view.wordWrap') { userToggledWrap = true; setTimeout(applyWrap, 0); } });
  emitter.on('settings', () => { for (const d of wb.allTextDocs()) applyDocClass(d); });
  registry.register('workbench.documentClasses', { title: 'Configure Document Classes (JSON)', category: 'Preferences', run: () => registry.run('workbench.openSettingsJson') });
}
