// Text transformation commands (FR-T01..T08, FR-ED04, FR-ED06) built on the pure core.
import * as T from '/core/textTools.mjs';
import { md5 } from '/core/md5.mjs';
import * as C from '/core/convert.mjs';
import { registry } from '../commands.mjs';
import { formDialog, inputBox, toast } from '../ui.mjs';
import { invoke } from '../util.mjs';
import * as wb from '../workbench.mjs';
import { state } from '../state.mjs';
/* global monaco */

/** Apply fn to each selection (or whole document). lineMode expands selections to full lines. */
export function transform(fn, { lineMode = false, wholeIfEmpty = true } = {}) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return true;
  if (ed.getOption(monaco.editor.EditorOption.readOnly)) { toast('Document is read-only', 'err'); return true; }
  let sels = ed.getSelections(); const empty = sels.every((s) => s.isEmpty());
  let ranges;
  if (empty && wholeIfEmpty) ranges = [m.getFullModelRange()];
  else ranges = sels.filter((s) => !s.isEmpty()).map((s) => (lineMode ? new monaco.Range(s.startLineNumber, 1, s.endColumn === 1 && s.endLineNumber > s.startLineNumber ? s.endLineNumber - 1 : s.endLineNumber, m.getLineMaxColumn(s.endColumn === 1 && s.endLineNumber > s.startLineNumber ? s.endLineNumber - 1 : s.endLineNumber)) : s));
  if (!ranges.length) return false;
  try {
    const edits = ranges.map((r) => ({ range: r, text: fn(m.getValueInRange(r)) }));
    m.pushStackElement(); ed.executeEdits('textmason-text', edits); m.pushStackElement();
  } catch (e) { toast(e.message, 'err'); }
  return true;
}
const selectionText = () => { const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return ''; const s = ed.getSelections().filter((x) => !x.isEmpty()); return s.length ? s.map((x) => m.getValueInRange(x)).join(m.getEOL()) : m.getValue(); };

export function installTextCommands() {
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Text' });
  R('text.upper', 'Convert to UPPERCASE', () => transform(T.upper, { wholeIfEmpty: false }) || wordFallback(T.upper));
  R('text.lower', 'Convert to lowercase', () => transform(T.lower, { wholeIfEmpty: false }) || wordFallback(T.lower));
  R('text.title', 'Convert to Title Case', () => transform(T.titleCase, { wholeIfEmpty: false }) || wordFallback(T.titleCase));
  R('text.sentence', 'Convert to Sentence case', () => transform(T.sentenceCase, { wholeIfEmpty: false }));
  R('text.invert', 'Invert Case', () => transform(T.invertCase, { wholeIfEmpty: false }) || wordFallback(T.invertCase));
  R('text.sortAsc', 'Sort Lines Ascending', () => transform((t) => T.sortLines(t), { lineMode: true }));
  R('text.sortDesc', 'Sort Lines Descending', () => transform((t) => T.sortLines(t, { descending: true }), { lineMode: true }));
  R('text.sortDialog', 'Sort Lines…', sortDialog);
  R('text.dedupe', 'Remove Duplicate Lines', () => transform((t) => T.removeDuplicateLines(t), { lineMode: true }));
  R('text.dedupeConsecutive', 'Remove Consecutive Duplicate Lines', () => transform((t) => T.removeDuplicateLines(t, { consecutiveOnly: true }), { lineMode: true }));
  R('text.deleteBlank', 'Delete Blank Lines', () => transform((t) => T.deleteBlankLines(t), { lineMode: true }));
  R('text.reverse', 'Reverse Line Order', () => transform(T.reverseLines, { lineMode: true }));
  R('text.shuffle', 'Shuffle Lines', () => transform((t) => T.shuffleLines(t), { lineMode: true }));
  R('text.trimTrailing', 'Trim Trailing Whitespace', () => transform(T.trimTrailing, { lineMode: true }));
  R('text.trimLeading', 'Trim Leading Whitespace', () => transform(T.trimLeading, { lineMode: true }));
  R('text.trimBoth', 'Trim Leading and Trailing Whitespace', () => transform(T.trimBoth, { lineMode: true }));
  R('text.tabsToSpaces', 'Convert Tabs to Spaces', () => transform((t) => T.tabsToSpaces(t, tabSize())));
  R('text.spacesToTabs', 'Convert Leading Spaces to Tabs', () => transform((t) => T.spacesToTabs(t, tabSize())));
  R('text.joinLines', 'Join Lines', () => transform((t) => T.joinLines(t), { lineMode: true, wholeIfEmpty: false }) || wbTrigger('editor.action.joinLines'));
  R('text.joinLinesSpaces', 'Join Lines with Spaces', () => transform(T.joinLinesWithSpaces, { lineMode: true, wholeIfEmpty: false }));
  R('text.splitLines', 'Split Lines at Width…', async () => { const w = await inputBox({ placeholder: 'Maximum line width', value: '80' }); if (+w > 0) transform((t) => T.splitLinesAt(t, +w), { lineMode: true }); });
  R('text.align', 'Align on…', async () => { const tok = await inputBox({ placeholder: 'Align selected lines on this text', value: '=' }); if (tok) transform((t) => T.alignOn(t, tok), { lineMode: true, wholeIfEmpty: false }); });
  R('text.b64enc', 'Base64 Encode', () => transform(T.base64Encode)); R('text.b64dec', 'Base64 Decode', () => transform(T.base64Decode));
  R('text.urlenc', 'URL Encode (full)', () => transform(T.urlEncodeFull)); R('text.urlencSel', 'URL Encode (selective)', () => transform(T.urlEncodeSelective)); R('text.urldec', 'URL Decode', () => transform(T.urlDecode));
  R('text.htmlenc', 'HTML Entity Encode', () => transform(T.htmlEncode)); R('text.htmldec', 'HTML Entity Decode', () => transform(T.htmlDecode));
  R('text.jsonEsc', 'JSON Escape', () => transform(T.jsonEscape)); R('text.jsonUnesc', 'JSON Unescape', () => transform(T.jsonUnescape));
  R('text.jsonPretty', 'JSON Pretty Print', () => transform((t) => T.jsonPretty(t, tabSize()))); R('text.jsonMinify', 'JSON Minify', () => transform(T.jsonMinify));
  R('text.xmlPretty', 'XML Pretty Print', () => transform((t) => T.xmlPretty(t, ' '.repeat(tabSize()))));
  const hash = (algo) => async () => {
    const bytes = new TextEncoder().encode(selectionText());
    const hex = algo === 'MD5' ? md5(bytes) : [...new Uint8Array(await crypto.subtle.digest(algo, bytes))].map((b) => b.toString(16).padStart(2, '0')).join('');
    await invoke('clipboard:write', hex); toast(`${algo}: ${hex} (copied)`, 'ok', { timeout: 6000 });
  };
  R('text.md5', 'MD5 Hash to Clipboard', hash('MD5')); R('text.sha1', 'SHA-1 Hash to Clipboard', hash('SHA-1')); R('text.sha256', 'SHA-256 Hash to Clipboard', hash('SHA-256'));
  R('edit.columnEditor', 'Column Editor (insert text / numbers)…', columnEditor);
  // developer utilities (FR-UTIL-004..007, FR-CODE-011/013/014)
  const U = (id, title, run) => registry.register(id, { title, run, category: 'Tools' });
  U('text.uuid', 'Insert UUID', () => insertAtCursors(() => C.uuidv4()));
  U('text.timestamp', 'Convert Unix Timestamp ↔ Date', () => {
    const t = selectionText().trim();
    if (!t) { insertAtCursors(() => String(Math.floor(Date.now() / 1000))); return toast('Inserted the current Unix time. Select a timestamp or date to convert it.', 'info'); }
    let r; try { r = C.convertTimestamp(t); } catch (e) { return toast(e.message, 'err'); }
    transform(() => r.text, { wholeIfEmpty: false });
    toast(r.kind === 'fromUnix' ? `${t} (${r.unit}) = ${r.iso}` : `${r.iso} = ${r.seconds} s`, 'ok', { timeout: 6000 });
  });
  const toNew = (fn, language) => () => { const src = selectionText() || wb.activeEditor()?.getModel()?.getValue() || ''; let out; try { out = fn(src); } catch (e) { return toast(e.message, 'err'); } wb.showDoc(wb.newUntitled({ text: out, language }).id); };
  U('text.jsonToXml', 'Convert JSON to XML (new document)', toNew((t) => C.jsonToXml(t, ' '.repeat(tabSize())), 'xml'));
  U('text.xmlToJson', 'Convert XML to JSON (new document)', toNew((t) => C.xmlToJson(t, tabSize()), 'json'));
  const validate = (fn, name) => () => {
    const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
    const r = fn(m.getValue()); const sub = m.onDidChangeContent(() => { sub.dispose(); if (!m.isDisposed()) monaco.editor.setModelMarkers(m, 'textmason-validate', []); }); // markers go stale on edit
    monaco.editor.setModelMarkers(m, 'textmason-validate', r.ok ? [] : [{ severity: monaco.MarkerSeverity.Error, message: r.message, startLineNumber: r.line, startColumn: r.column, endLineNumber: r.line, endColumn: r.column + 1 }]);
    if (r.ok) return toast(`${name} is valid.`, 'ok');
    ed.setPosition({ lineNumber: r.line, column: r.column }); ed.revealLineInCenter(r.line); toast(`${name} error at line ${r.line}, column ${r.column}: ${r.message}`, 'err', { timeout: 8000 });
  };
  U('text.jsonValidate', 'Validate JSON', validate(C.validateJson, 'JSON'));
  U('text.xmlValidate', 'Validate XML (well-formed)', validate(C.validateXml, 'XML'));
  R('edit.transposeChars', 'Transpose Characters', () => transposeOnLines(T.transposeChars));
  R('edit.transposeWords', 'Transpose Words', () => transposeOnLines(T.transposeWords));
  R('edit.transposeLines', 'Transpose Lines (swap with the line above)', transposeLines);
  R('text.reflowParagraph', 'Reflow Paragraph to Wrap Column', () => paragraphCmd((t) => T.reflowParagraphs(t, wrapCol())));
  R('text.joinParagraphs', 'Join Lines of Each Paragraph', () => paragraphCmd(T.joinParagraphs));
  U('text.sqlFormat', 'Format SQL', () => transform((t) => C.formatSql(t, { indent: ' '.repeat(tabSize()) }).replace(/\n$/, t.endsWith('\n') ? '\n' : '')));
}
// FR-TP-019 transpose; FR-TP-018 paragraph reflow and join
function transposeOnLines(fn) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m || ed.getOption(monaco.editor.EditorOption.readOnly)) return;
  const edits = []; const sels = [];
  for (const s of ed.getSelections()) {
    const ln = s.positionLineNumber; const r = fn(m.getLineContent(ln), s.positionColumn); if (!r) { sels.push(s); continue; }
    edits.push({ range: new monaco.Range(ln, 1, ln, m.getLineMaxColumn(ln)), text: r.line }); sels.push(new monaco.Selection(ln, r.col, ln, r.col));
  }
  if (edits.length) { m.pushStackElement(); ed.executeEdits('textmason-transpose', edits, sels); m.pushStackElement(); }
}
function transposeLines() {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m || ed.getOption(monaco.editor.EditorOption.readOnly)) return;
  const lines = [...new Set(ed.getSelections().map((s) => s.positionLineNumber))].filter((l) => l > 1).sort((a, b) => b - a);
  if (!lines.length) return;
  const edits = lines.map((l) => ({ range: new monaco.Range(l - 1, 1, l, m.getLineMaxColumn(l)), text: m.getLineContent(l) + m.getEOL() + m.getLineContent(l - 1) }));
  m.pushStackElement(); ed.executeEdits('textmason-transpose', edits, lines.map((l) => { const n = Math.min(l + 1, m.getLineCount()); return new monaco.Selection(n, 1, n, 1); })); m.pushStackElement();
}
/** Paragraph(s) under the cursor, or the selected lines. */
function paragraphRange(ed, m) {
  const s = ed.getSelection();
  if (!s.isEmpty()) return new monaco.Range(s.startLineNumber, 1, s.endLineNumber, m.getLineMaxColumn(s.endLineNumber));
  let a = s.startLineNumber; let b = a; const blank = (l) => !m.getLineContent(l).trim();
  if (blank(a)) return null;
  while (a > 1 && !blank(a - 1)) a--; while (b < m.getLineCount() && !blank(b + 1)) b++;
  return new monaco.Range(a, 1, b, m.getLineMaxColumn(b));
}
function paragraphCmd(fn) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  if (ed.getOption(monaco.editor.EditorOption.readOnly)) return toast('Document is read-only', 'err');
  const r = paragraphRange(ed, m); if (!r) return toast('Place the cursor in a paragraph or select lines.', 'info');
  const text = m.getValueInRange(r); const out = fn(text); if (out === text) return;
  m.pushStackElement(); ed.executeEdits('textmason-paragraph', [{ range: r, text: out }]); m.pushStackElement();
}
const wrapCol = () => Number(state.settings['editor.wordWrapColumn']) || 80;

function insertAtCursors(make) {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  ed.executeEdits('textmason-insert', ed.getSelections().map((s) => ({ range: s, text: make(), forceMoveMarkers: true })));
}
const tabSize = () => wb.activeEditor()?.getModel()?.getOptions().tabSize || 4;
const wbTrigger = (id) => { const ed = wb.activeEditor(); ed?.trigger('textmason', id); };
function wordFallback(fn) { // no selection: transform word at caret (like most editors)
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  const p = ed.getPosition(); const w = m.getWordAtPosition(p); if (!w) return;
  ed.executeEdits('textmason', [{ range: new monaco.Range(p.lineNumber, w.startColumn, p.lineNumber, w.endColumn), text: fn(w.word) }]);
}

async function sortDialog() {
  const keyOpts = [['none', '(none)'], ['whole', 'Whole line'], ['column', 'Column range a-b'], ['field', 'Delimited field n']];
  const r = await formDialog('Sort Lines', [
    { id: 'order', label: 'Order', type: 'select', value: 'asc', options: [['asc', 'Ascending'], ['desc', 'Descending']], half: true },
    { id: 'delimiter', label: 'Field delimiter', value: ',', half: true, hint: 'Use \\t for tab' },
    { id: 'k1', label: 'Key 1', type: 'select', value: 'whole', options: keyOpts, half: true }, { id: 'p1', label: 'Key 1 parameter (e.g. 5-10 or 2)', half: true },
    { id: 'k2', label: 'Key 2', type: 'select', value: 'none', options: keyOpts, half: true }, { id: 'p2', label: 'Key 2 parameter', half: true },
    { id: 'k3', label: 'Key 3', type: 'select', value: 'none', options: keyOpts, half: true }, { id: 'p3', label: 'Key 3 parameter', half: true },
    { id: 'numeric', label: 'Numeric comparison', type: 'checkbox', half: true }, { id: 'caseSensitive', label: 'Case sensitive', type: 'checkbox', half: true },
    { id: 'unique', label: 'Remove duplicates', type: 'checkbox', half: true },
  ], { okLabel: 'Sort', description: 'Sorts the selected lines, or the whole document when nothing is selected.' });
  if (!r) return;
  const delim = r.delimiter.replace(/\\t/g, '\t') || ',';
  const keys = [[r.k1, r.p1], [r.k2, r.p2], [r.k3, r.p3]].filter(([k]) => k !== 'none').map(([k, p]) => {
    if (k === 'column') { const [a, b] = String(p).split(/[-:,\s]+/).map(Number); return { type: 'column', start: a || 1, end: b || undefined }; }
    if (k === 'field') return { type: 'field', delimiter: delim, index: +p || 1 };
    return { type: 'whole' };
  });
  transform((t) => T.sortLines(t, { descending: r.order === 'desc', numeric: r.numeric, caseSensitive: r.caseSensitive, unique: r.unique, keys: keys.filter((k) => k.type !== 'whole').length ? keys.map((k) => (k.type === 'whole' ? { type: 'column', start: 1 } : k)) : [] }), { lineMode: true });
}

async function columnEditor() {
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  const r = await formDialog('Column Editor', [
    { id: 'mode', label: 'Insert', type: 'select', value: 'number', options: [['number', 'Numbers'], ['text', 'Text']], half: true },
    { id: 'text', label: 'Text to insert', half: true },
    { id: 'start', label: 'Initial number', type: 'number', value: 1, half: true }, { id: 'step', label: 'Increase by', type: 'number', value: 1, half: true },
    { id: 'pad', label: 'Pad to width (0 = none)', type: 'number', value: 0, half: true },
    { id: 'radix', label: 'Format', type: 'select', value: '10', options: [['10', 'Decimal'], ['16', 'Hex'], ['8', 'Octal'], ['2', 'Binary']], half: true },
  ], { okLabel: 'Insert', description: 'Inserts at every cursor / column-selection line. With one caret, inserts at that column on every line down to the end of the selection (or document).' });
  if (!r) return;
  let sels = ed.getSelections().slice().sort((a, b) => a.startLineNumber - b.startLineNumber);
  let targets;
  if (sels.length > 1) targets = sels.map((s) => ({ line: s.startLineNumber, col: s.startColumn, range: s }));
  else {
    const s = sels[0]; const col = s.positionColumn; const from = s.startLineNumber; const to = s.isEmpty() ? m.getLineCount() : s.endLineNumber;
    targets = []; for (let l = from; l <= to; l++) targets.push({ line: l, col });
  }
  const values = T.columnSequence(targets.length, r.mode === 'text' ? { text: r.text } : { start: r.start, step: r.step, pad: r.pad, radix: +r.radix });
  const edits = targets.map((t, i) => {
    if (t.range && !t.range.isEmpty()) return { range: t.range, text: values[i] };
    const max = m.getLineMaxColumn(t.line); const padSpaces = t.col > max ? ' '.repeat(t.col - max) : '';
    const c = Math.min(t.col, max); return { range: new monaco.Range(t.line, c, t.line, c), text: padSpaces + values[i] };
  });
  m.pushStackElement(); ed.executeEdits('textmason-column', edits); m.pushStackElement();
}
