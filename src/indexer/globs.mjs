// Minimal glob and .gitignore support (MIT-free, in-house).
import path from 'node:path';

/** Convert a glob (`**`, `*`, `?`, `{a,b}`, `[abc]`) to a RegExp matched against a /-separated relative path. */
export function globToRegExp(glob) {
  let g = glob.trim().replace(/\\/g, '/'); if (g.startsWith('./')) g = g.slice(2);
  let re = ''; let inGroup = false;
  for (let i = 0; i < g.length; i++) {
    const c = g[i];
    if (c === '*') { if (g[i + 1] === '*') { re += g[i + 2] === '/' ? '(?:.*/)?' : '.*'; i += g[i + 2] === '/' ? 2 : 1; } else re += '[^/]*'; }
    else if (c === '?') re += '[^/]';
    else if (c === '{') { re += '(?:'; inGroup = true; }
    else if (c === '}' && inGroup) { re += ')'; inGroup = false; }
    else if (c === ',' && inGroup) re += '|';
    else if (c === '[') { const j = g.indexOf(']', i); if (j > i) { re += '[' + g.slice(i + 1, j).replace(/^!/, '^') + ']'; i = j; } else re += '\\['; }
    else re += c.replace(/[.+^$()|\\]/g, '\\$&');
  }
  const anchored = g.includes('/') && !g.startsWith('**');
  return new RegExp((anchored ? '^' : '(?:^|/)') + re + '$', process.platform === 'win32' ? 'i' : '');
}

/** Parse a .gitignore into a predicate (fullPath, isDir) => ignored. Supports negation, dir-only, anchoring. */
export function parseGitignore(text, baseDir) {
  const rules = [];
  for (let line of text.split(/\r?\n/)) {
    if (!line.trim() || line.startsWith('#')) continue;
    line = line.replace(/\s+$/, '');
    const neg = line.startsWith('!'); if (neg) line = line.slice(1);
    const dirOnly = line.endsWith('/'); if (dirOnly) line = line.slice(0, -1);
    const anchored = line.startsWith('/') || line.slice(0, -1).includes('/');
    if (line.startsWith('/')) line = line.slice(1);
    const re = globToRegExp(anchored ? line : '**/' + line);
    rules.push({ neg, dirOnly, re: anchored ? new RegExp('^' + re.source.replace(/^\(\?:\^\|\/\)|^\^/, ''), re.flags) : re });
  }
  return (full, isDir) => {
    const rel = path.relative(baseDir, full).split(path.sep).join('/');
    if (rel.startsWith('..')) return false;
    let ignored = false;
    for (const r of rules) { if (r.dirOnly && !isDir) continue; if (r.re.test(rel)) ignored = !r.neg; }
    return ignored;
  };
}
