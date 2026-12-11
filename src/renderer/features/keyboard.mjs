// Global keyboard layer: keybindings + chords, macro recording/playback (FR-M01/M02), overtype (FR-ED17),
// clipboard history (FR-M04).
import { registry, keybindings, normalizeEvent } from '../commands.mjs';
import { MacroRecorder, playMacro, describeStep } from '/core/macro.mjs';
import { state, emitter } from '../state.mjs';
import { invoke } from '../util.mjs';
import { quickPick, inputBox, toast, isOverlayOpen } from '../ui.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

export const recorder = new MacroRecorder();
let lastMacro = []; let playing = false;

const NAV_KEYS = { // key (normalized) -> monaco command, recorded during macro recording
  Left: 'cursorLeft', Right: 'cursorRight', Up: 'cursorUp', Down: 'cursorDown', Home: 'cursorHome', End: 'cursorEnd', PageUp: 'cursorPageUp', PageDown: 'cursorPageDown',
  'Shift+Left': 'cursorLeftSelect', 'Shift+Right': 'cursorRightSelect', 'Shift+Up': 'cursorUpSelect', 'Shift+Down': 'cursorDownSelect', 'Shift+Home': 'cursorHomeSelect', 'Shift+End': 'cursorEndSelect',
  'Ctrl+Left': 'cursorWordStartLeft', 'Ctrl+Right': 'cursorWordEndRight', 'Ctrl+Shift+Left': 'cursorWordStartLeftSelect', 'Ctrl+Shift+Right': 'cursorWordEndRightSelect',
  'Ctrl+Home': 'cursorTop', 'Ctrl+End': 'cursorBottom', 'Ctrl+Shift+Home': 'cursorTopSelect', 'Ctrl+Shift+End': 'cursorBottomSelect',
  Backspace: 'deleteLeft', Delete: 'deleteRight', 'Ctrl+Backspace': 'deleteWordLeft', 'Ctrl+Delete': 'deleteWordRight', Tab: 'tab', 'Shift+Tab': 'outdent',
};
const editorHasFocus = () => { const a = document.activeElement; return !!a && !!a.closest?.('.monaco-editor') && !a.closest('.monaco-editor .find-widget') && !a.closest('.monaco-editor .rename-box'); };

function overtypePrepare(ed) {
  const m = ed.getModel(); if (!m) return;
  ed.setSelections(ed.getSelections().map((s) => {
    if (!s.isEmpty()) return s; const max = m.getLineMaxColumn(s.positionLineNumber);
    return s.positionColumn < max ? new monaco.Selection(s.positionLineNumber, s.positionColumn, s.positionLineNumber, s.positionColumn + 1) : s;
  }));
}

export function installKeyboard() {
  keybindings.onPending = (k) => { state.pendingChord = k; emitter.emit('status'); };
  window.addEventListener('keydown', (e) => {
    if (e.isComposing || e.keyCode === 229) return;
    if (isOverlayOpen()) return; // quick pick & dialogs handle their own keys
    const target = e.target;
    const inPlainInput = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable) && !target.closest('.monaco-editor');
    const k = normalizeEvent(e);
    if (inPlainInput && k && !/^(Ctrl|Alt|Meta|F\d)/.test(k) && !/^F\d+$/.test(k)) return; // typing in sidebar inputs
    if (inPlainInput && ['Ctrl+A', 'Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Z', 'Ctrl+Y', 'Ctrl+Left', 'Ctrl+Right', 'Ctrl+Backspace'].includes(k)) return;
    const id = keybindings.resolve(e);
    if (id === 'pending' || id === 'swallow') { e.preventDefault(); e.stopPropagation(); return; }
    if (id) {
      if (id.startsWith('editor.') || id.startsWith('actions.') ) { if (!wb.activeEditor()?.getModel()) return; }
      e.preventDefault(); e.stopPropagation();
      registry.run(id, undefined, { source: 'key' });
      return;
    }
    if (!editorHasFocus()) return;
    const ed = wb.activeEditor(); if (!ed || !ed.getModel() || ed.getOption(monaco.editor.EditorOption.readOnly)) return;
    const printable = e.key.length === 1 && !e.ctrlKey && !e.metaKey && !(e.altKey && !e.getModifierState('AltGraph'));
    if (state.recording) {
      if (printable) { e.preventDefault(); e.stopPropagation(); if (state.overtype) overtypePrepare(ed); ed.trigger('keyboard', 'type', { text: e.key }); recorder.type(e.key); return; }
      if (k === 'Enter' || k === 'Shift+Enter') { e.preventDefault(); e.stopPropagation(); ed.trigger('keyboard', 'type', { text: '\n' }); recorder.type('\n'); return; }
      if (NAV_KEYS[k]) { e.preventDefault(); e.stopPropagation(); ed.trigger('keyboard', NAV_KEYS[k], null); recorder.command(NAV_KEYS[k]); return; }
    } else if (printable && state.overtype) overtypePrepare(ed);
  }, true);

  // Record command invocations (menus, palette, keys) while recording
  registry.onRun((id, args, source) => { if (state.recording && !playing && source !== 'macro') recorder.command(id, args); });

  // Clipboard history: copy/cut inside TextMason + OS clipboard when the window regains focus
  const pushClip = (t) => { if (!t || !t.trim()) return; const i = clipHistory.indexOf(t); if (i >= 0) clipHistory.splice(i, 1); clipHistory.unshift(t); clipHistory.length = Math.min(clipHistory.length, 30); };
  const onCopy = () => setTimeout(async () => pushClip(await invoke('clipboard:read')), 30);
  document.addEventListener('copy', onCopy, true); document.addEventListener('cut', onCopy, true);
  window.addEventListener('focus', onCopy);

  const R = (id, title, run) => registry.register(id, { title, run, category: 'Macro' });
  R('macro.toggleRecording', 'Start/Stop Macro Recording', () => {
    if (!state.recording) { recorder.start(); state.recording = true; toast('Recording macro… press Ctrl+Shift+R to stop', 'info', { timeout: 2500 }); }
    else { lastMacro = recorder.stop(); state.recording = false; toast(`Macro recorded: ${lastMacro.length} step(s). Ctrl+Shift+M to play.`, 'ok'); }
    emitter.emit('status'); emitter.emit('macros');
  });
  R('macro.startRecording', 'Start Macro Recording', () => { if (!state.recording) registry.run('macro.toggleRecording'); });
  R('macro.stopRecording', 'Stop Macro Recording', () => { if (state.recording) registry.run('macro.toggleRecording'); });
  R('macro.play', 'Play Macro', () => play(lastMacro, { times: 1 }));
  R('macro.playMultiple', 'Play Macro Multiple Times…', async () => { const n = await inputBox({ placeholder: 'Number of times to play the macro', value: '10' }); if (n && +n > 0) play(lastMacro, { times: +n }); });
  R('macro.playOnSelection', 'Play Macro on Each Selected Line', () => play(lastMacro, { lines: selectedLines() }));
  R('macro.playToEnd', 'Play Macro to End of File', () => play(lastMacro, { untilEnd: true }));
  R('macro.save', 'Save Recorded Macro…', async () => {
    if (!lastMacro.length) return toast('Record a macro first (Ctrl+Shift+R).', 'err');
    const name = await inputBox({ placeholder: 'Macro name' }); if (!name) return;
    const store = await invoke('store:get', 'macros'); store.macros = (store.macros || []).filter((m) => m.name !== name); store.macros.push({ name, steps: lastMacro, created: Date.now() });
    await invoke('store:set', 'macros', store); registerSavedMacros(store); emitter.emit('macros'); toast(`Saved macro “${name}”. Assign a shortcut via Keyboard Shortcuts (command macro.run.${slug(name)}).`, 'ok', { timeout: 6000 });
  });
  R('macro.runSaved', 'Run Saved Macro…', async () => { const { macros = [] } = await invoke('store:get', 'macros'); const p = await quickPick(macros.map((m) => ({ label: m.name, description: `${m.steps.length} steps`, m })), { placeholder: 'Run saved macro' }); if (p) play(p.m.steps, { times: 1 }); });
  R('macro.viewSteps', 'View Recorded Macro Steps', () => import('../ui.mjs').then((u) => u.infoDialog('Recorded macro', lastMacro.map((s, i) => `${String(i + 1).padStart(3)}. ${describeStep(s)}`).join('\n') || '(empty)', { mono: true })));
  R('macro.edit', 'Edit Saved Macros (JSON)', async () => wb.showDoc((await wb.openStoreDoc('macros')).id));
  R('edit.pasteFromHistory', 'Paste from Clipboard History…', async () => {
    const p = await quickPick(clipHistory.map((t, i) => ({ label: t.replace(/\s+/g, ' ').slice(0, 120), description: `${t.length} chars`, t, i })), { placeholder: 'Paste from clipboard history', emptyText: 'Clipboard history is empty' });
    if (p) { const ed = wb.activeEditor(); ed?.focus(); ed?.executeEdits('textmason', ed.getSelections().map((s) => ({ range: s, text: p.t, forceMoveMarkers: true }))); }
  });
  invoke('store:get', 'macros').then(registerSavedMacros);
  emitter.on('store:reload:macros', registerSavedMacros);
}
export const clipHistory = [];
export const getLastMacro = () => lastMacro;
export const setLastMacro = (steps) => { lastMacro = steps; };
const slug = (s) => s.toLowerCase().replace(/[^\w]+/g, '-');
export function registerSavedMacros(store) {
  for (const c of registry.list()) if (c.id.startsWith('macro.run.')) registry.unregister(c.id); // renamed or deleted macros drop their command
  for (const m of store.macros || []) registry.register('macro.run.' + slug(m.name), { title: `Run Macro: ${m.name}`, category: 'Macro', run: () => play(m.steps, { times: 1 }) });
}

/** Lines covered by the selections (a selection ending at column 1 does not include that line). */
export function selectedLines() {
  const ed = wb.activeEditor(); const set = new Set();
  for (const s of ed?.getSelections() || []) { const end = s.endColumn === 1 && s.endLineNumber > s.startLineNumber ? s.endLineNumber - 1 : s.endLineNumber; for (let l = s.startLineNumber; l <= end; l++) set.add(l); }
  return [...set];
}
export async function play(steps, opts) {
  if (!steps?.length) return toast('No macro recorded yet (Ctrl+Shift+R to record).', 'err');
  if (state.recording) return toast('Stop recording before playing a macro.', 'err');
  if (playing) return toast('A macro is already playing.', 'err');
  const ed = wb.activeEditor(); const m = ed?.getModel(); if (!m) return;
  playing = true; ed.updateOptions({ quickSuggestions: false, autoClosingBrackets: 'never', autoClosingQuotes: 'never', suggestOnTriggerCharacters: false });
  m.pushStackElement();
  try {
    const host = {
      exec: async (s) => { if (s.t === 'type') ed.trigger('macro', 'type', { text: s.text }); else await registry.run(s.id, s.args, { source: 'macro' }); },
      position: () => { const p = ed.getPosition(); return p.lineNumber + ':' + p.column; },
      atEnd: () => { const p = ed.getPosition(); return p.lineNumber >= m.getLineCount() && p.column >= m.getLineMaxColumn(p.lineNumber) && m.getLineContent(p.lineNumber) === ''; },
      isLastLine: () => ed.getPosition().lineNumber >= m.getLineCount(),
    };
    let n = 0;
    if (opts.lines) { // FR-TP-002: once per selected line, bottom-up so line numbers above stay valid; one undo step
      const before = m.getValue(); const startAlt = m.getAlternativeVersionId();
      for (const ln of [...opts.lines].sort((a, b) => b - a)) { if (ln > m.getLineCount()) continue; ed.setPosition({ lineNumber: ln, column: 1 }); n += await playMacro(steps, host, { times: 1 }); }
      // cursor moves split Monaco's undo groups; collapse the whole run into one edit so one Undo reverts it
      const after = m.getValue(); const pos = ed.getPosition();
      while (m.getAlternativeVersionId() !== startAlt && m.canUndo()) m.undo();
      if (m.getValue() === before && after !== before) {
        let p = 0; while (p < before.length && p < after.length && before[p] === after[p]) p++;
        let q = 0; while (q < before.length - p && q < after.length - p && before[before.length - 1 - q] === after[after.length - 1 - q]) q++;
        m.pushStackElement(); m.pushEditOperations([], [{ range: monaco.Range.fromPositions(m.getPositionAt(p), m.getPositionAt(before.length - q)), text: after.slice(p, after.length - q) }], () => null);
        ed.setPosition(pos);
      } else while (m.getValue() !== after && m.canRedo()) m.redo(); // could not rewind cleanly: keep the result as played
    } else n = await playMacro(steps, host, opts);
    if (opts.untilEnd || opts.times > 1 || opts.lines) toast(`Macro played ${n} time(s)`, 'ok', { timeout: 2000 });
  } finally {
    m.pushStackElement(); playing = false;
    ed.updateOptions({ quickSuggestions: true, autoClosingBrackets: state.settings['editor.autoClosingBrackets'], autoClosingQuotes: 'languageDefined', suggestOnTriggerCharacters: true });
  }
}
