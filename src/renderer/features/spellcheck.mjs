// Spell check: underlines unknown words in prose files and in comments/strings of code files.
// Checks only the visible part of each editor (plus a margin); suggestions and "Add to dictionary" via quick fix (Ctrl+.).
import { invoke, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { toast } from '../ui.mjs';
import { extractWords, isProse, isProseToken } from '/core/spellWords.mjs';
import { saveSettings } from './settings.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const OWNER = 'textmason-spell';
const known = new Map(); // word -> true (correct) | false (misspelled)
const ignored = new Set();
const enabled = () => state.settings['spell.enabled'] !== false;

/** Words to check in lines [from, to] of a model, with 1-based positions. */
function wordsIn(model, from, to) {
  const lang = model.getLanguageId(); const out = [];
  if (isProse(lang)) {
    for (let ln = from; ln <= to; ln++) for (const w of extractWords(model.getLineContent(ln))) out.push({ ...w, line: ln });
    return out;
  }
  // tokenize from a little above so multi-line comments that start off-screen are recognised
  const start = Math.max(1, from - 300);
  const lines = []; for (let ln = start; ln <= to; ln++) lines.push(model.getLineContent(ln));
  const tokens = monaco.editor.tokenize(lines.join('\n'), lang);
  for (let i = from - start; i < lines.length; i++) {
    const line = lines[i]; const toks = tokens[i] || [];
    for (let t = 0; t < toks.length; t++) {
      if (!isProseToken(toks[t].type)) continue;
      const a = toks[t].offset; const b = t + 1 < toks.length ? toks[t + 1].offset : line.length;
      for (const w of extractWords(line.slice(a, b))) out.push({ word: w.word, offset: a + w.offset, line: start + i });
    }
  }
  return out;
}

async function checkEditor(ed) {
  const model = ed?.getModel(); if (!model || model.isDisposed()) return;
  if (!enabled() || model.getValueLength() > 5e6) { monaco.editor.setModelMarkers(model, OWNER, []); return; }
  const ranges = ed.getVisibleRanges(); if (!ranges.length) return;
  const from = Math.max(1, ranges[0].startLineNumber - 50); const to = Math.min(model.getLineCount(), ranges[ranges.length - 1].endLineNumber + 50);
  const version = model.getVersionId(); const words = wordsIn(model, from, to);
  const unknown = [...new Set(words.map((w) => w.word))].filter((w) => !known.has(w) && !ignored.has(w));
  if (unknown.length) {
    const bad = new Set(await invoke('spell:check', unknown).catch(() => []));
    for (const w of unknown) known.set(w, !bad.has(w));
  }
  if (model.isDisposed() || model.getVersionId() !== version || !enabled()) return; // edited or switched off meanwhile
  monaco.editor.setModelMarkers(model, OWNER, words.filter((w) => known.get(w.word) === false && !ignored.has(w.word)).map((w) => ({
    severity: monaco.MarkerSeverity.Info, message: `"${w.word}" is not in the dictionary`, source: 'Spelling',
    startLineNumber: w.line, startColumn: w.offset + 1, endLineNumber: w.line, endColumn: w.offset + 1 + w.word.length,
  })));
}
const checkAll = () => {
  if (!enabled()) { monaco.editor.removeAllMarkers(OWNER); return; } // every file, including tabs already closed
  for (const g of wb.groups) checkEditor(g.editor);
};
const checkSoon = debounce(checkAll, 400);

async function addWord(word) {
  if (!word) return;
  await invoke('spell:add', word); known.set(word, true); checkAll();
  toast(`Added "${word}" to your dictionary.`, 'ok', { timeout: 2500 });
}
function wordAtCursor() { const ed = wb.activeEditor(); const m = ed?.getModel(); const p = ed?.getPosition(); return m && p ? m.getWordAtPosition(p)?.word : null; }

export function installSpellcheck() {
  const hook = (g) => { if (g.spellHooked) return; g.spellHooked = true; g.editor.onDidScrollChange(checkSoon); g.editor.onDidChangeModelContent(checkSoon); g.editor.onDidChangeModel(checkSoon); };
  emitter.on('active', () => { wb.groups.forEach(hook); checkSoon(); });
  emitter.on('settings', () => (enabled() ? checkSoon() : checkAll())); // switching off clears at once; a debounce can be starved by editor events
  monaco.editor.onWillDisposeModel((m) => monaco.editor.setModelMarkers(m, OWNER, [])); // closed files keep no spelling marks
  emitter.on('doc:closed', (d) => { if (d.model && !d.model.isDisposed()) monaco.editor.setModelMarkers(d.model, OWNER, []); }); // models are released a moment later
  monaco.editor.registerCommand('textmason.spell.add', (_a, word) => addWord(word));
  monaco.editor.registerCommand('textmason.spell.ignore', (_a, word) => { ignored.add(word); checkAll(); });
  monaco.languages.registerCodeActionProvider('*', {
    async provideCodeActions(model, _range, context) {
      const actions = [];
      for (const mk of context.markers.filter((x) => x.source === 'Spelling')) {
        const word = model.getValueInRange(mk);
        for (const s of await invoke('spell:suggest', word).catch(() => [])) {
          actions.push({ title: `Change to "${s}"`, kind: 'quickfix', diagnostics: [mk], isPreferred: !actions.length, edit: { edits: [{ resource: model.uri, versionId: model.getVersionId(), textEdit: { range: mk, text: s } }] } });
        }
        actions.push({ title: `Add "${word}" to dictionary`, kind: 'quickfix', diagnostics: [mk], command: { id: 'textmason.spell.add', title: 'Add to dictionary', arguments: [word] } });
        actions.push({ title: `Ignore "${word}" in this session`, kind: 'quickfix', diagnostics: [mk], command: { id: 'textmason.spell.ignore', title: 'Ignore', arguments: [word] } });
      }
      return { actions, dispose() {} };
    },
  });
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Spelling' });
  R('spell.toggle', 'Toggle Spell Check', () => saveSettings({ 'spell.enabled': !enabled() }));
  R('spell.addWord', 'Add Word at Cursor to Dictionary', () => addWord(wordAtCursor()));
  setTimeout(() => { wb.groups.forEach(hook); checkAll(); }, 0);
}
