// Function list / outline (FR-V05): regex symbol rules per language.
// Each rule: [regex with group 1 = name, kind]. Comments are not stripped (good enough for navigation).

const R = (src, kind, flags = 'gm') => ({ re: new RegExp(src, flags), kind });
const RULES = {
  javascript: [R('^\\s*(?:export\\s+)?(?:default\\s+)?(?:async\\s+)?function\\s*\\*?\\s*([\\w$]+)', 'function'), R('^\\s*(?:export\\s+)?(?:default\\s+)?class\\s+([\\w$]+)', 'class'),
    R('^\\s*(?:export\\s+)?(?:const|let|var)\\s+([\\w$]+)\\s*=\\s*(?:async\\s*)?(?:function|\\([^)]*\\)\\s*=>|[\\w$]+\\s*=>)', 'function'),
    R('^\\s+(?:static\\s+)?(?:async\\s+)?(?!if\\b|for\\b|while\\b|switch\\b|catch\\b|return\\b)([\\w$]+)\\s*\\([^)]*\\)\\s*\\{', 'method')],
  python: [R('^\\s*(?:async\\s+)?def\\s+(\\w+)', 'function'), R('^\\s*class\\s+(\\w+)', 'class')],
  java: [R('^\\s*(?:[\\w@]+\\s+)*(?:class|interface|enum|record)\\s+(\\w+)', 'class'),
    R('^\\s*(?:(?:public|protected|private|static|final|abstract|synchronized|native|default)\\s+)*(?:<[^>]+>\\s+)?[\\w<>\\[\\],.? ]+\\s+(\\w+)\\s*\\([^;]*$', 'method')],
  csharp: [R('^\\s*(?:[\\w]+\\s+)*(?:class|interface|struct|enum|record)\\s+(\\w+)', 'class'),
    R('^\\s*(?:(?:public|protected|private|internal|static|virtual|override|async|abstract|sealed)\\s+)+[\\w<>\\[\\],.? ]+\\s+(\\w+)\\s*\\(', 'method')],
  c: [R('^[\\w*\\s]+?\\b(\\w+)\\s*\\([^;]*\\)\\s*\\{?\\s*$', 'function'), R('^\\s*(?:typedef\\s+)?struct\\s+(\\w+)', 'struct')],
  go: [R('^func\\s+(?:\\([^)]*\\)\\s*)?(\\w+)', 'function'), R('^type\\s+(\\w+)', 'type')],
  rust: [R('^\\s*(?:pub(?:\\([^)]*\\))?\\s+)?(?:async\\s+)?fn\\s+(\\w+)', 'function'), R('^\\s*(?:pub\\s+)?(?:struct|enum|trait|impl)\\s+(\\w+)', 'type')],
  php: [R('^\\s*(?:(?:public|protected|private|static|abstract|final)\\s+)*function\\s+(\\w+)', 'function'), R('^\\s*(?:abstract\\s+|final\\s+)?class\\s+(\\w+)', 'class')],
  ruby: [R('^\\s*def\\s+([\\w.?!]+)', 'method'), R('^\\s*(?:class|module)\\s+([\\w:]+)', 'class')],
  kotlin: [R('^\\s*(?:[\\w]+\\s+)*fun\\s+(?:<[^>]+>\\s*)?(?:[\\w.]+\\.)?(\\w+)', 'function'), R('^\\s*(?:[\\w]+\\s+)*(?:class|interface|object)\\s+(\\w+)', 'class')],
  swift: [R('^\\s*(?:[\\w@]+\\s+)*func\\s+(\\w+)', 'function'), R('^\\s*(?:[\\w@]+\\s+)*(?:class|struct|enum|protocol|extension)\\s+(\\w+)', 'type')],
  dart: [R('^\\s*(?:abstract\\s+)?class\\s+(\\w+)', 'class'), R('^\\s*(?:static\\s+)?(?:Future<[^>]*>|void|[A-Z]\\w*(?:<[^>]*>)?|int|double|bool|String)\\s+(\\w+)\\s*\\(', 'function')],
  markdown: [R('^(#{1,6}\\s+.+)$', 'heading')],
  sql: [R('^\\s*create\\s+(?:or\\s+replace\\s+)?(?:table|view|procedure|function|trigger)\\s+([\\w.\\[\\]"]+)', 'object', 'gmi')],
  shell: [R('^\\s*(?:function\\s+)?([\\w-]+)\\s*\\(\\)\\s*\\{?', 'function')],
  powershell: [R('^\\s*function\\s+([\\w-]+)', 'function', 'gmi')],
  css: [R('^\\s*([^{}@/][^{]*?)\\s*\\{', 'rule')],
  ini: [R('^\\s*\\[([^\\]]+)\\]', 'section')],
  yaml: [R('^([\\w-]+):', 'key')],
};
RULES.typescript = RULES.javascript; RULES.cpp = RULES.c; RULES.objectivec = RULES.c; RULES.scss = RULES.css; RULES.less = RULES.css;

export const outlineLanguages = () => Object.keys(RULES);

export function outline(text, languageId) {
  const rules = RULES[languageId]; if (!rules) return [];
  const starts = [0]; for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) starts.push(i + 1);
  const lineOf = (idx) => { let lo = 0, hi = starts.length - 1; while (lo < hi) { const m = (lo + hi + 1) >> 1; if (starts[m] <= idx) lo = m; else hi = m - 1; } return lo + 1; };
  const seen = new Set(); const out = [];
  for (const { re, kind } of rules) {
    re.lastIndex = 0;
    for (const m of text.matchAll(re)) {
      const name = m[1].trim(); if (!name || /^(if|for|while|switch|return|else|new|catch)$/.test(name)) continue;
      const line = lineOf(m.index + m[0].indexOf(m[1]));
      const key = line + ':' + name; if (seen.has(key)) continue; seen.add(key);
      out.push({ name, kind, line, indent: (m[0].match(/^\s*/)[0] || '').replace(/\t/g, '    ').length });
    }
  }
  return out.sort((a, b) => a.line - b.line);
}

/** Enclosing symbol chain: walk back from the cursor taking symbols with decreasing indentation. */
export function symbolChain(syms, line) {
  const chain = []; let indent = Infinity;
  for (let i = syms.length - 1; i >= 0; i--) { const s = syms[i]; if (s.line <= line && s.indent < indent) { chain.unshift(s); indent = s.indent; if (indent === 0) break; } }
  return chain;
}
