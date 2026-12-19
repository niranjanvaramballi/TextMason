// Token Minimizer for TextMason (Electron and Rust/Tauri builds share this extension API).
// The engine (core.js) is the same one used by the web page and the VS Code extension.
const textmason = require('textmason');
const TM = require('./core.js');

const PRESETS = [
  ['code', 'Comments, indentation and blank lines. Safe for code.'],
  ['logs', 'Timestamps, IDs, repeated lines and library stack frames.'],
  ['prompt', 'Filler words and pleasantries in plain-text prompts.'],
  ['json', 'Minify JSON and drop null or empty fields.'],
  ['max', 'Everything in Code plus Python docstrings and double spaces.']
];
const cfg = () => textmason.workspace.getConfiguration('tokenMinimizer');
let sessionPreset = null;
let timer = null;          // status bar refresh   // chosen with Choose Preset… until TextMason restarts (settings are read-only for extensions)

function presetFor(doc) {
  let name = sessionPreset || cfg().get('preset', 'code');
  if (!PRESETS.some(([p]) => p === name)) name = 'code';
  if (cfg().get('autoPreset', true) && doc) {
    const file = String(doc.path || doc.uri || '').toLowerCase();
    if (doc.languageId === 'log' || /\.(log|out)$/.test(file)) name = 'logs';
    else if (doc.languageId === 'plaintext' && /\.(txt|prompt)$/.test(file)) name = 'prompt';
  }
  return name;
}
const fileName = (doc) => String(doc.path || doc.uri || '');
const baseName = (doc) => fileName(doc).split(/[\\/]/).pop() || 'untitled';
const run = (text, doc) => TM.minimize(text, TM.presetOptions(presetFor(doc), cfg().get('keepDirectives', true)), TM.langForEditor(doc.languageId, fileName(doc)));

const isEmpty = (r) => r.startLineNumber === r.endLineNumber && r.startColumn === r.endColumn;
const before = (a, b) => a.startLineNumber - b.startLineNumber || a.startColumn - b.startColumn;
function wholeRange(doc) {
  const lines = doc.getText().split(/\r\n|\r|\n/);
  return { startLineNumber: 1, startColumn: 1, endLineNumber: lines.length, endColumn: lines[lines.length - 1].length + 1 };
}
/** The selected text (all selections, in order) or the whole document. */
function target() {
  const doc = textmason.editor.activeDocument;
  if (!doc) return null;
  const sels = textmason.editor.selections.filter((s) => !isEmpty(s)).sort(before);
  if (sels.length) return { doc, text: sels.map((s) => doc.getText(s)).join('\n'), ranges: sels, whole: false };
  return { doc, text: doc.getText(), ranges: [wholeRange(doc)], whole: true };
}
const need = () => { const t = target(); if (!t) textmason.window.showWarningMessage('Token Minimizer: open a file or select some text first.'); return t; };
const lineRange = (t) => (t.whole ? '' : ` (lines ${t.ranges[0].startLineNumber}-${t.ranges[t.ranges.length - 1].endLineNumber})`);
const fence = (text, lang) => { const ticks = '`'.repeat(Math.max(3, ...(text.match(/`{3,}/g) || []).map((m) => m.length + 1))); return `${ticks}${lang || ''}\n${text.replace(/\n$/, '')}\n${ticks}`; };

exports.activate = function activate() {
  const reg = (id, fn) => textmason.commands.registerCommand(id, fn);

  reg('tokenMinimizer.copy', async () => {
    const t = need(); if (!t) return null;
    const r = run(t.text, t.doc);
    await textmason.env.clipboard.writeText(r.out);
    textmason.window.showInformationMessage(`Copied minimized ${t.whole ? 'file' : 'selection'}: ${TM.summary(r)}`);
    return { before: r.before, after: r.after, lang: r.lang };
  });

  reg('tokenMinimizer.copyMarkdown', async () => {
    const t = need(); if (!t) return null;
    const r = run(t.text, t.doc);
    const head = cfg().get('includeFileName', true) ? `${baseName(t.doc)}${lineRange(t)}\n` : '';
    await textmason.env.clipboard.writeText(head + fence(r.out, t.doc.languageId === 'plaintext' ? '' : t.doc.languageId) + '\n');
    textmason.window.showInformationMessage(`Copied as Markdown: ${TM.summary(r)}`);
    return { before: r.before, after: r.after, lang: r.lang };
  });

  reg('tokenMinimizer.replace', async () => {
    const t = need(); if (!t) return null;
    const results = t.ranges.map((range) => run(t.doc.getText(range), t.doc));
    await textmason.editor.edit(t.ranges.map((range, k) => ({ range, text: results[k].out })));
    const r = { before: results.reduce((a, x) => a + x.before, 0), after: results.reduce((a, x) => a + x.after, 0) };
    const choice = await textmason.window.showInformationMessage(`Minimized in place: ${TM.summary(r)}`, 'Undo');
    if (choice === 'Undo') await textmason.commands.executeCommand('edit.undo');
    return r;
  });

  reg('tokenMinimizer.choosePreset', async () => {
    const cur = presetFor(null);
    const p = await textmason.window.showQuickPick(PRESETS.map(([label, detail]) => ({ label, description: label === cur ? 'current' : '', detail })), { placeHolder: 'Token Minimizer preset (until restart; set tokenMinimizer.preset in settings.json to keep it)' });
    if (p) { sessionPreset = p.label; update(); }
    return p ? p.label : null;
  });

  reg('tokenMinimizer.showStats', async () => {
    const t = need(); if (!t) return null;
    const r = run(t.text, t.doc);
    const top = r.steps.filter((s) => s.saved > 0).sort((a, b) => b.saved - a.saved).slice(0, 4).map((s) => `${s.name} −${TM.fmtN(s.saved)}`).join(', ');
    const lang = (TM.SPECS[r.lang] && TM.SPECS[r.lang].name.split(' / ')[0]) || r.lang;
    const choice = await textmason.window.showInformationMessage(`${TM.summary(r)}${top ? ` · ${top}` : ''}. Language: ${lang}`, 'Copy Minimized');
    if (choice === 'Copy Minimized') await textmason.commands.executeCommand('tokenMinimizer.copy');
    return { before: r.before, after: r.after, lang: r.lang, steps: r.steps };
  });

  /* status bar */
  const item = textmason.window.createStatusBarItem('right', 9);
  item.command = 'tokenMinimizer.showStats';
  function update() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      const doc = textmason.editor.activeDocument;
      if (!cfg().get('statusBar', true) || !doc) { item.hide(); return; }
      const text = doc.getText();
      if (text.length > cfg().get('maxLiveSizeKB', 512) * 1024) { item.text = 'Tokens: click to measure'; item.tooltip = 'Token Minimizer: large file, not measured live'; item.show(); return; }
      const r = run(text, doc);
      item.text = `Tokens ${TM.fmtN(r.before)} → ${TM.fmtN(r.after)}`;
      item.tooltip = `Token Minimizer (${presetFor(doc)} preset): about ${TM.summary(r)}. Click for details; Ctrl+Alt+M copies the minimized text.`;
      item.show();
    }, 250);
  }
  textmason.editor.onDidChangeActiveDocument(update);
  textmason.workspace.onDidChangeTextDocument((doc) => { const a = textmason.editor.activeDocument; if (a && doc.uri === a.uri) update(); });
  update();
};

exports.deactivate = function deactivate() { clearTimeout(timer); };
