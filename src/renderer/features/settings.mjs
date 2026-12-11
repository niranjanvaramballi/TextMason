// Settings → editor options, themes (FR-K01, FR-K03, FR-K04, FR-ED10/11/22).
import { state, emitter } from '../state.mjs';
import { invoke } from '../util.mjs';
import { formDialog } from '../ui.mjs';
/* global monaco */

export const heavyOff = { minimap: { enabled: false }, folding: false, wordWrap: 'off', occurrencesHighlight: 'off', renderValidationDecorations: 'off', stickyScroll: { enabled: false }, bracketPairColorization: { enabled: false }, guides: { indentation: false } };

export function editorOptions() {
  const s = state.settings; const size = Math.max(6, (s['editor.fontSize'] || 14) + state.zoom);
  return {
    fontFamily: s['editor.fontFamily'], fontSize: size, fontLigatures: !!s['editor.fontLigatures'], lineHeight: s['editor.lineHeight'] || 0,
    tabSize: s['editor.tabSize'], insertSpaces: s['editor.insertSpaces'], detectIndentation: true,
    wordWrap: s['editor.wordWrap'], wordWrapColumn: s['editor.wordWrapColumn'],
    lineNumbers: s['editor.lineNumbers'], minimap: { enabled: !!s['editor.minimap'], showSlider: 'always' },
    renderWhitespace: s['editor.renderWhitespace'], renderControlCharacters: true, rulers: s['editor.rulers'] || [],
    cursorStyle: s['editor.cursorStyle'], cursorBlinking: s['editor.cursorBlinking'], stickyScroll: { enabled: !!s['editor.stickyScroll'] },
    autoIndent: 'full', formatOnPaste: !!s['editor.autoIndentOnPaste'], autoClosingBrackets: s['editor.autoClosingBrackets'],
    linkedEditing: !!s['editor.matchTags'], bracketPairColorization: { enabled: !!s['editor.bracketPairColorization'] },
    folding: !!s['editor.folding'], showFoldingControls: 'mouseover', guides: { indentation: !!s['editor.guides.indentation'], bracketPairs: 'active' },
    accessibilitySupport: s['editor.accessibilitySupport'], smoothScrolling: !!s['editor.smoothScrolling'], links: !!s['editor.links'],
    glyphMargin: true, multiCursorModifier: 'alt', columnSelection: false, dragAndDrop: true, mouseWheelZoom: true,
    copyWithSyntaxHighlighting: true, emptySelectionClipboard: true, find: { addExtraSpaceOnTop: false, seedSearchStringFromSelection: 'selection' },
    gotoLocation: { multipleDefinitions: 'peek' }, definitionLinkOpensInPeek: false, editContext: false,
    unicodeHighlight: { ambiguousCharacters: false }, wordBasedSuggestions: 'matchingDocuments', suggest: { showWords: true, snippetsPreventQuickSuggestions: false },
    largeFileOptimizations: true, occurrencesHighlight: 'singleFile', theme: undefined,
  };
}

// ---- Themes (original palettes, IP-06)
export function defineThemes() {
  monaco.editor.defineTheme('textmason-dark', { base: 'vs-dark', inherit: true, rules: [
    { token: 'comment', foreground: '6f7a72', fontStyle: 'italic' }, { token: 'keyword', foreground: 'e8743b' }, { token: 'string', foreground: 'b5c97a' },
    { token: 'number', foreground: 'd9a05b' }, { token: 'type', foreground: '7fc4c9' }, { token: 'predefined', foreground: 'c99ad8' }, { token: 'constant', foreground: 'd9a05b' },
    { token: 'tag', foreground: 'e8743b' }, { token: 'attribute.name', foreground: 'd9a05b' }, { token: 'attribute.value', foreground: 'b5c97a' }, { token: 'delimiter', foreground: 'a5a29b' }, { token: 'operator', foreground: 'c7b8a3' },
  ], colors: { 'editor.background': '#16181d', 'editor.foreground': '#d9d6cf', 'editorLineNumber.foreground': '#4d525e', 'editorLineNumber.activeForeground': '#e8a07a', 'editor.selectionBackground': '#3a4256', 'editor.lineHighlightBackground': '#1d2028', 'editorCursor.foreground': '#e8743b', 'editorIndentGuide.background1': '#262a33', 'editorWhitespace.foreground': '#3a3f4a', 'editorGutter.background': '#16181d', 'minimap.background': '#16181d', 'editorWidget.background': '#1c1f26', 'editorBracketMatch.border': '#e8743b80' } });
  monaco.editor.defineTheme('textmason-light', { base: 'vs', inherit: true, rules: [
    { token: 'comment', foreground: '8a8f86', fontStyle: 'italic' }, { token: 'keyword', foreground: 'b4501f' }, { token: 'string', foreground: '4f7a1f' },
    { token: 'number', foreground: '9a5b12' }, { token: 'type', foreground: '1f6f75' }, { token: 'predefined', foreground: '7d3f96' }, { token: 'tag', foreground: 'b4501f' }, { token: 'attribute.name', foreground: '9a5b12' },
  ], colors: { 'editor.background': '#fbfbf9', 'editor.foreground': '#2a2723', 'editorLineNumber.foreground': '#b6b1a6', 'editorLineNumber.activeForeground': '#b4501f', 'editor.lineHighlightBackground': '#f1efe9', 'editorCursor.foreground': '#b4501f', 'editor.selectionBackground': '#e6d9c8' } });
  monaco.editor.defineTheme('textmason-hc', { base: 'hc-black', inherit: true, rules: [{ token: 'keyword', foreground: 'ffd400' }, { token: 'string', foreground: '7CFC00' }, { token: 'comment', foreground: 'b0b0b0' }], colors: { 'editorCursor.foreground': '#ffd400' } });
}
let mql = null;
export function resolveTheme() {
  const t = state.settings['workbench.theme'] || 'textmason-dark';
  if (t !== 'auto') return t;
  mql = mql || matchMedia('(prefers-color-scheme: dark)');
  return mql.matches ? 'textmason-dark' : 'textmason-light';
}
export function applyTheme() {
  const t = resolveTheme();
  document.body.className = document.body.className.replace(/theme-\S+/g, '').trim() + ' theme-' + t;
  monaco.editor.setTheme(t);
}

export async function saveSettings(patch) {
  state.settings = await invoke('store:set', 'settings', { ...state.settings, ...patch });
  emitter.emit('settings', state.settings);
}

/** Settings UI for common options (FR-K01). */
export async function settingsDialog() {
  const s = state.settings;
  const r = await formDialog('Settings', [
    { id: 'workbench.theme', label: 'Theme', type: 'select', value: s['workbench.theme'], options: [['textmason-dark', 'Ember Dark'], ['textmason-light', 'Ember Light'], ['textmason-hc', 'High Contrast'], ['auto', 'Follow OS']], half: true },
    { id: 'editor.fontSize', label: 'Font size', type: 'number', value: s['editor.fontSize'], half: true },
    { id: 'editor.fontFamily', label: 'Font family', value: s['editor.fontFamily'] },
    { id: 'editor.tabSize', label: 'Tab size', type: 'number', value: s['editor.tabSize'], half: true },
    { id: 'editor.wordWrap', label: 'Word wrap', type: 'select', value: s['editor.wordWrap'], options: [['off', 'Off'], ['on', 'On'], ['wordWrapColumn', 'At column'], ['bounded', 'Bounded']], half: true },
    { id: 'editor.renderWhitespace', label: 'Show whitespace', type: 'select', value: s['editor.renderWhitespace'], options: [['none', 'None'], ['selection', 'In selection'], ['boundary', 'Boundary'], ['trailing', 'Trailing'], ['all', 'All']], half: true },
    { id: 'editor.lineNumbers', label: 'Line numbers', type: 'select', value: s['editor.lineNumbers'], options: [['on', 'On'], ['off', 'Off'], ['relative', 'Relative']], half: true },
    { id: 'files.defaultEncoding', label: 'Default encoding (new files)', type: 'select', value: s['files.defaultEncoding'], options: state.info.encodings, half: true },
    { id: 'files.fallbackEncoding', label: 'Fallback encoding (non-UTF-8 files)', type: 'select', value: s['files.fallbackEncoding'], options: state.info.encodings, half: true },
    { id: 'files.eol', label: 'Default line ending', type: 'select', value: s['files.eol'], options: [['auto', 'OS default'], ['CRLF', 'CRLF (Windows)'], ['LF', 'LF (Unix/macOS)']], half: true },
    { id: 'files.autoSave', label: 'Auto save to disk', type: 'select', value: s['files.autoSave'], options: [['off', 'Off (hot exit keeps unsaved work)'], ['afterDelay', 'After delay'], ['onFocusChange', 'On focus change']], half: true },
    { id: 'files.largeFileThresholdMB', label: 'Large File Viewer threshold (MB)', type: 'number', value: s['files.largeFileThresholdMB'], half: true },
    { id: 'editor.insertSpaces', label: 'Insert spaces for Tab', type: 'checkbox', value: s['editor.insertSpaces'], half: true },
    { id: 'editor.minimap', label: 'Document map (minimap)', type: 'checkbox', value: s['editor.minimap'], half: true },
    { id: 'editor.stickyScroll', label: 'Sticky scroll', type: 'checkbox', value: s['editor.stickyScroll'], half: true },
    { id: 'editor.fontLigatures', label: 'Font ligatures', type: 'checkbox', value: s['editor.fontLigatures'], half: true },
    { id: 'files.trimTrailingWhitespace', label: 'Trim trailing whitespace on save', type: 'checkbox', value: s['files.trimTrailingWhitespace'], half: true },
    { id: 'files.insertFinalNewline', label: 'Insert final newline on save', type: 'checkbox', value: s['files.insertFinalNewline'], half: true },
    { id: 'search.useGitignore', label: 'Find in Files honours .gitignore', type: 'checkbox', value: s['search.useGitignore'], half: true },
    { id: 'java.navigation.enabled', label: 'Java Ctrl+Click navigation', type: 'checkbox', value: s['java.navigation.enabled'], half: true },
  ], { okLabel: 'Save', description: 'All settings, including advanced ones, are in settings.json (Command Palette → Open Settings (JSON)).' });
  if (r) await saveSettings(r);
}
