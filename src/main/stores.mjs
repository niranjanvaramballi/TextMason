// JSON stores in the user-data folder + hot-exit journal (FR-K01, FR-F05, FR-F06, §8).
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { DEFAULT_TOOLS } from '../core/tooling.mjs';
import { SAMPLE_UDL } from '../core/udl.mjs';
import { stripJsonComments } from '../core/jsonc.mjs';
export { stripJsonComments };

export const SETTINGS_VERSION = 1;
export const DEFAULT_SETTINGS = {
  $version: SETTINGS_VERSION,
  'workbench.theme': 'textmason-dark', // textmason-dark | textmason-light | textmason-hc | auto
  'workbench.sideBar.visible': true, 'workbench.panel.visible': false, 'workbench.statusBar.visible': true,
  'editor.fontFamily': "'Cascadia Code', Consolas, 'JetBrains Mono', Menlo, monospace", 'editor.fontSize': 14, 'editor.fontLigatures': false, 'editor.lineHeight': 0,
  'editor.tabSize': 4, 'editor.insertSpaces': true, 'editor.wordWrap': 'off', 'editor.wordWrapColumn': 100,
  'editor.lineNumbers': 'on', 'editor.minimap': true, 'editor.renderWhitespace': 'selection', 'editor.showEol': false,
  'editor.rulers': [], 'editor.cursorStyle': 'line', 'editor.cursorBlinking': 'blink', 'editor.stickyScroll': true,
  'editor.autoIndentOnPaste': false, 'editor.autoClosingBrackets': 'languageDefined', 'editor.matchTags': true,
  'editor.bracketPairColorization': true, 'editor.folding': true, 'editor.guides.indentation': true,
  'editor.accessibilitySupport': 'auto', 'editor.smoothScrolling': false, 'editor.links': true,
  'files.fallbackEncoding': 'windows1252', 'files.defaultEncoding': 'utf8', 'files.eol': 'auto',
  'files.largeFileThresholdMB': 32, 'files.heavyFeaturesOffMB': 10, 'files.autoSave': 'off', 'files.autoSaveDelay': 1000,
  'files.autoReloadClean': true, 'files.trimTrailingWhitespace': false, 'files.insertFinalNewline': false,
  'files.recentLimit': 20, 'files.exclude': ['.git', 'node_modules', '.svn', '.hg', '__pycache__', '.idea', '.vs'],
  'search.useGitignore': true, 'search.maxResults': 20000, 'search.includeHidden': true, 'breadcrumbs.enabled': true, 'spell.enabled': true,
  'files.documentClasses': [{ name: 'Makefile', patterns: ['Makefile', '*.mk'], insertSpaces: false, tabSize: 8 }, { name: 'Python', patterns: ['*.py', '*.pyw'], insertSpaces: true, tabSize: 4 }, { name: 'YAML', patterns: ['*.yml', '*.yaml'], insertSpaces: true, tabSize: 2 }, { name: 'Windows batch', patterns: ['*.bat', '*.cmd'], eol: 'CRLF' }],
  'diff.inline': false, 'diff.ignoreWhitespace': false, 'diff.ignoreCase': false, 'diff.ignoreBlank': false, 'diff.ignoreEol': true, 'diff.collapse': false, 'diff.context': 3, 'diff.view': 'editor', 'diff.granularity': 'word',
  'merge.autoMergeNonConflicting': true, 'merge.ignoreWhitespace': false,
  'git.path': '', // ---- git: Git executable; empty = PATH, then the standard install folders
  'git.pullRebase': false, // ---- git: pull with --rebase instead of a merge
  'java.navigation.enabled': true, 'java.index.exclude': ['target', 'build', 'out', 'bin', '.gradle'],
  'terminal.shell.windows': 'cmd.exe', 'terminal.shell.osx': '', 'terminal.shell.linux': '',
  // ---- terminal: integrated (node-pty) terminal; empty shell = auto-detect, empty cwd = workspace folder, fontSize 0 = editor size - 1
  'terminal.shell': '', 'terminal.shellArgs': [], 'terminal.cwd': '', 'terminal.env': {}, 'terminal.fontSize': 0, 'terminal.scrollback': 5000,
  'tools.outputPattern': '', 'window.restoreSession': true, 'window.alwaysOnTop': false,
  // ---- debug: adapter locations (empty = found on PATH; jsDebugPath = folder of the js-debug standalone DAP server)
  'debug.pythonPath': '', 'debug.jsDebugPath': '', 'debug.nodePath': '', 'debug.dlvPath': '', 'debug.lldbDapPath': '', 'debug.gdbPath': '', 'debug.netcoredbgPath': '', 'debug.javaDebugPort': 0,
  // ---- lsp: language servers (presets start when their command is on PATH; lsp.servers adds/overrides by id; log: error | info | messages | verbose)
  'lsp.enabled': true, 'lsp.servers': {}, 'lsp.log': 'info',
};

const DEFAULTS = {
  settings: DEFAULT_SETTINGS,
  keybindings: [],
  session: { documents: [], groups: [], folder: null, layout: {} },
  recent: { files: [], folders: [] },
  clips: { groups: [
    { name: 'HTML', clips: [
      { name: 'Bold', text: '<b>$SEL$</b>' }, { name: 'Link', text: '<a href="$CARET$">$SEL$</a>' },
      { name: 'Div with class', text: '<div class="$CARET$">\n  $SEL$\n</div>' }, { name: 'HTML5 skeleton', text: '<!doctype html>\n<html lang="en">\n<head>\n  <meta charset="utf-8">\n  <title>$CARET$</title>\n</head>\n<body>\n</body>\n</html>\n' },
    ] },
    { name: 'General', clips: [
      { name: 'Quote selection', text: '"$SEL$"' }, { name: 'TODO comment', text: '// TODO: $CARET$' }, { name: 'Separator', text: '// ' + '-'.repeat(60) },
    ] },
  ] },
  macros: { macros: [] },
  spelling: { words: [] }, // ---- spell check: personal dictionary
  debug: { breakpoints: {}, functionBreakpoints: [], exceptionFilters: null, watches: [], lastConfig: '' }, // ---- debug
  tools: { tools: DEFAULT_TOOLS },
  snippets: { snippets: [
    { language: 'java', prefix: 'psvm', body: 'public static void main(String[] args) {\n\t$0\n}', description: 'main method' },
    { language: 'java', prefix: 'sout', body: 'System.out.println($0);', description: 'print line' },
    { language: 'javascript', prefix: 'log', body: 'console.log($0);', description: 'console.log' },
    { language: 'python', prefix: 'ifmain', body: "if __name__ == '__main__':\n    ${1:main()}", description: 'main guard' },
  ] },
  history: { find: [], replace: [], include: [], folder: [] },
  languages: { languages: [SAMPLE_UDL] },
};
export const STORE_NAMES = Object.keys(DEFAULTS);

export class Stores {
  constructor(dir) { this.dir = dir; this.cache = new Map(); fs.mkdirSync(dir, { recursive: true }); }
  file(name) { return path.join(this.dir, name + '.json'); }
  get(name) {
    if (!STORE_NAMES.includes(name)) throw new Error('unknown store ' + name);
    if (this.cache.has(name)) return this.cache.get(name);
    let v;
    try { v = JSON.parse(stripJsonComments(fs.readFileSync(this.file(name), 'utf8'))); } catch { v = structuredClone(DEFAULTS[name]); }
    if (name === 'settings') v = migrateSettings(v);
    this.cache.set(name, v); return v;
  }
  set(name, value) {
    if (!STORE_NAMES.includes(name)) throw new Error('unknown store ' + name);
    if (name === 'settings') value = { ...DEFAULT_SETTINGS, ...value, $version: SETTINGS_VERSION };
    this.cache.set(name, value);
    const f = this.file(name); const tmp = f + '.tmp';
    fs.writeFileSync(tmp, JSON.stringify(value, null, 2)); fs.renameSync(tmp, f);
    return value;
  }
  settings() { return this.get('settings'); }
  /** FR-K05: export/import everything as a single JSON blob. */
  exportAll() { const o = { textmasonBackup: 1, created: new Date().toISOString() }; for (const n of STORE_NAMES) if (n !== 'session') o[n] = this.get(n); return o; }
  importAll(o) { if (!o || o.textmasonBackup !== 1) throw new Error('Not a TextMason backup file'); for (const n of STORE_NAMES) if (n in o && n !== 'session') this.set(n, o[n]); }
  defaults(name) { return structuredClone(DEFAULTS[name]); }
}

function migrateSettings(v) {
  const out = { ...DEFAULT_SETTINGS, ...(v || {}) };
  out.$version = SETTINGS_VERSION; // future migrations go here (NFR-10)
  return out;
}

/** Hot-exit journal (FR-F06): one JSON file per dirty document, written temp+rename. */
export class HotExit {
  constructor(dir) { this.dir = dir; fs.mkdirSync(dir, { recursive: true }); }
  async write(docId, data) {
    const f = path.join(this.dir, safeId(docId) + '.json'); const tmp = f + '.tmp';
    await fsp.writeFile(tmp, JSON.stringify(data)); await fsp.rename(tmp, f); return true;
  }
  async remove(docId) { try { await fsp.unlink(path.join(this.dir, safeId(docId) + '.json')); } catch { /* none */ } return true; }
  async list() {
    const out = [];
    for (const f of await fsp.readdir(this.dir)) {
      if (!f.endsWith('.json')) continue;
      try { out.push(JSON.parse(await fsp.readFile(path.join(this.dir, f), 'utf8'))); } catch { /* corrupt entry: skip */ }
    }
    return out;
  }
  async clearExcept(ids) { const keep = new Set(ids.map(safeId)); for (const f of await fsp.readdir(this.dir)) if (f.endsWith('.json') && !keep.has(f.slice(0, -5))) await fsp.unlink(path.join(this.dir, f)).catch(() => {}); }
}
const safeId = (id) => String(id).replace(/[^\w-]/g, '_');
