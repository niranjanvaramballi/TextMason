// Language detection, User Defined Languages and snippets (FR-L01/L02/L03/L09, FR-M05, FR-ED12).
import { compileMonarch, compileLanguageConfiguration, foldingRanges, validateUdl } from '/core/udl.mjs';
import { basename, extname, invoke } from '../util.mjs';
import { toast } from '../ui.mjs';
/* global monaco */

// Extra mappings for files Monaco does not claim (mobile & build files, FR-L09)
const EXTRA_EXT = { '.gradle': 'java', '.kts': 'kotlin', '.plist': 'xml', '.storyboard': 'xml', '.xib': 'xml', '.entitlements': 'xml', '.csproj': 'xml', '.props': 'xml', '.targets': 'xml', '.xaml': 'xml', '.svg': 'xml', '.pom': 'xml', '.iml': 'xml', '.arb': 'json', '.jsonc': 'json', '.log': 'plaintext', '.env': 'ini', '.properties': 'ini', '.toml': 'ini', '.gitignore': 'shell', '.editorconfig': 'ini', '.mm': 'objective-c', '.h': 'cpp', '.cmd': 'bat', '.psm1': 'powershell', '.mjs': 'javascript', '.cjs': 'javascript' };
const EXTRA_NAMES = { 'dockerfile': 'dockerfile', 'makefile': 'shell', 'podfile': 'ruby', 'gemfile': 'ruby', 'rakefile': 'ruby', 'jenkinsfile': 'java', 'cmakelists.txt': 'shell', '.bashrc': 'shell', '.zshrc': 'shell', 'pubspec.lock': 'yaml' };
const FIRST_LINE = [[/^#!.*\bpython/, 'python'], [/^#!.*\b(bash|sh|zsh)\b/, 'shell'], [/^#!.*\bnode\b/, 'javascript'], [/^#!.*\bperl\b/, 'perl'], [/^#!.*\bruby\b/, 'ruby'], [/^#!.*\bphp\b/, 'php'], [/^<\?xml/, 'xml'], [/^<!doctype html/i, 'html'], [/^<\?php/, 'php'], [/^\s*[{[]\s*$/, null]];
const userLangs = new Map(); // id -> {def, disposables}

export function detectLanguage(path, head = '') {
  const name = basename(path || '').toLowerCase(); const ext = extname(path || '');
  for (const [id, { def }] of userLangs) if ((def.extensions || []).some((e) => name.endsWith(e.toLowerCase())) || (def.firstLine && safeRe(def.firstLine)?.test(head.split('\n')[0]))) return id;
  if (EXTRA_NAMES[name]) return EXTRA_NAMES[name];
  const langs = monaco.languages.getLanguages();
  for (const l of langs) if ((l.filenames || []).some((f) => f.toLowerCase() === name)) return l.id;
  let best = null, bestLen = 0;
  for (const l of langs) for (const e of l.extensions || []) if (name.endsWith(e.toLowerCase()) && e.length > bestLen) { best = l.id; bestLen = e.length; }
  if (best) return best;
  if (EXTRA_EXT[ext]) return EXTRA_EXT[ext];
  const first = head.split(/\r?\n/)[0] || '';
  for (const [re, id] of FIRST_LINE) if (id && re.test(first)) return id;
  for (const l of langs) if (l.firstLine && safeRe(l.firstLine)?.test(first)) return l.id;
  return 'plaintext';
}
const safeRe = (s) => { try { return new RegExp(s); } catch { return null; } };

export function languageItems() {
  const items = monaco.languages.getLanguages().map((l) => ({ label: (l.aliases && l.aliases[0]) || l.id, description: l.id + (l.extensions ? '  ' + l.extensions.slice(0, 4).join(' ') : ''), id: l.id }));
  return items.sort((a, b) => a.label.localeCompare(b.label));
}

/** (Re)register User Defined Languages from the "languages" store (FR-L03). */
export async function loadUserLanguages() {
  const store = await invoke('store:get', 'languages');
  for (const { disposables } of userLangs.values()) disposables.forEach((d) => d.dispose());
  userLangs.clear();
  for (const def of store.languages || []) {
    const errs = validateUdl(def); if (errs.length) { toast(`Language "${def.name || def.id}": ${errs.join('; ')}`, 'err'); continue; }
    if (!monaco.languages.getLanguages().some((l) => l.id === def.id)) monaco.languages.register({ id: def.id, aliases: [def.name], extensions: def.extensions || [] });
    const ds = [
      monaco.languages.setMonarchTokensProvider(def.id, compileMonarch(def)),
      monaco.languages.setLanguageConfiguration(def.id, compileLanguageConfiguration(def)),
    ];
    if ((def.folding || []).length) ds.push(monaco.languages.registerFoldingRangeProvider(def.id, { provideFoldingRanges: (model) => foldingRanges(model.getValue(), def).map((r) => ({ start: r.start, end: r.end - 1 > r.start ? r.end - 1 : r.end })) }));
    userLangs.set(def.id, { def, disposables: ds });
  }
  return userLangs.size;
}

// ---- Snippets as completion items (FR-M05)
let snippetDisposables = [];
export async function loadSnippets() {
  snippetDisposables.forEach((d) => d.dispose()); snippetDisposables = [];
  const { snippets = [] } = await invoke('store:get', 'snippets');
  const byLang = new Map(); for (const s of snippets) { const k = s.language || '*'; if (!byLang.has(k)) byLang.set(k, []); byLang.get(k).push(s); }
  const langs = byLang.has('*') ? monaco.languages.getLanguages().map((l) => l.id) : [...byLang.keys()];
  for (const lang of langs) {
    const list = [...(byLang.get(lang) || []), ...(byLang.get('*') || [])]; if (!list.length) continue;
    snippetDisposables.push(monaco.languages.registerCompletionItemProvider(lang, {
      provideCompletionItems: (model, pos) => {
        const w = model.getWordUntilPosition(pos); const range = new monaco.Range(pos.lineNumber, w.startColumn, pos.lineNumber, w.endColumn);
        return { suggestions: list.map((s) => ({ label: s.prefix, kind: monaco.languages.CompletionItemKind.Snippet, detail: s.description || 'Snippet', documentation: s.body, insertText: s.body, insertTextRules: monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet, range })) };
      },
    }));
  }
}
