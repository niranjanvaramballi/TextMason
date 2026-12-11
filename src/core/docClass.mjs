// Document classes (FR-TP-015): settings applied to files by name pattern, e.g.
// { "name": "Python", "patterns": ["*.py", "*.pyw"], "tabSize": 4, "insertSpaces": true, "wordWrap": "off",
//   "trimTrailingWhitespace": true, "eol": "LF", "encoding": "utf8" }
// Glob: * within a name, ** across folders, ? one character, {a,b} alternatives. Patterns without a slash match
// the file name; patterns with a slash match the end of the path.
function globSrc(g) {
  let out = ''; let depth = 0;
  for (let i = 0; i < g.length; i++) {
    const c = g[i];
    if (c === '*' && g[i + 1] === '*') { if (g[i + 2] === '/') { out += '(?:.*/)?'; i += 2; } else { out += '.*'; i++; } }
    else if (c === '*') out += '[^/]*';
    else if (c === '?') out += '[^/]';
    else if (c === '{') { out += '(?:'; depth++; }
    else if (c === '}' && depth) { out += ')'; depth--; }
    else if (c === ',' && depth) out += '|';
    else out += c.replace(/[.+^$()|[\]\\]/, '\\$&');
  }
  return out + ')'.repeat(depth);
}

/** First class whose pattern matches the file. ignoreCase: true on Windows and macOS. */
export function matchDocClass(filePath, classes, { ignoreCase = true } = {}) {
  if (!filePath || !Array.isArray(classes)) return null;
  const norm = filePath.replace(/\\/g, '/'); const base = norm.slice(norm.lastIndexOf('/') + 1); const f = ignoreCase ? 'i' : '';
  return classes.find((c) => (c.patterns || []).some((p) => (p.includes('/') ? new RegExp(`(?:^|/)${globSrc(p.replace(/^\//, ''))}$`, f).test(norm) : new RegExp(`^${globSrc(p)}$`, f).test(base)))) || null;
}

const WRAP = new Set(['off', 'on', 'wordWrapColumn', 'bounded']);
/** Validated subset of a class: unknown or invalid values are dropped. */
export function classOptions(c) {
  if (!c) return {};
  const o = {};
  if (Number.isInteger(c.tabSize) && c.tabSize >= 1 && c.tabSize <= 16) o.tabSize = c.tabSize;
  if (typeof c.insertSpaces === 'boolean') o.insertSpaces = c.insertSpaces;
  if (WRAP.has(c.wordWrap)) o.wordWrap = c.wordWrap;
  if (typeof c.trimTrailingWhitespace === 'boolean') o.trimTrailingWhitespace = c.trimTrailingWhitespace;
  if (['LF', 'CRLF'].includes(c.eol)) o.eol = c.eol;
  if (typeof c.encoding === 'string' && c.encoding) o.encoding = c.encoding;
  return o;
}
