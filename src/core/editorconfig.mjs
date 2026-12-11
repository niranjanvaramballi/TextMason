// .editorconfig parsing and matching (FR-E05).
export function parseEditorConfig(text) {
  const out = { root: false, sections: [] }; let cur = null;
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/\s*[#;].*$/, '').trim(); if (!line) continue;
    const sec = line.match(/^\[(.+)\]$/);
    if (sec) { cur = { glob: sec[1], props: {} }; out.sections.push(cur); continue; }
    const kv = line.match(/^([^=]+?)\s*=\s*(.*)$/); if (!kv) continue;
    const k = kv[1].toLowerCase(); const v = kv[2].toLowerCase();
    if (!cur) { if (k === 'root') out.root = v === 'true'; continue; }
    cur.props[k] = v;
  }
  return out;
}
export function ecGlobToRegExp(glob) {
  let g = glob; if (!g.includes('/')) g = '**/' + g; else if (g.startsWith('/')) g = g.slice(1);
  let re = ''; let depth = 0;
  for (let i = 0; i < g.length; i++) {
    const c = g[i];
    if (c === '*') { if (g[i + 1] === '*') { re += '.*'; i++; } else re += '[^/]*'; }
    else if (c === '?') re += '[^/]';
    else if (c === '{') { const end = g.indexOf('}', i); const body = g.slice(i + 1, end); const range = body.match(/^(-?\d+)\.\.(-?\d+)$/); if (range) { const [a, b] = [+range[1], +range[2]]; const nums = []; for (let n = Math.min(a, b); n <= Math.max(a, b); n++) nums.push(n); re += '(?:' + nums.join('|') + ')'; i = end; } else { re += '(?:'; depth++; } }
    else if (c === '}' && depth) { re += ')'; depth--; }
    else if (c === ',' && depth) re += '|';
    else if (c === '[') { const end = g.indexOf(']', i); re += '[' + g.slice(i + 1, end).replace(/^!/, '^') + ']'; i = end; }
    else re += c.replace(/[.+^$()|\\]/g, '\\$&');
  }
  return new RegExp('^' + re.replace(/^\.\*\//, '(?:.*/)?') + '$');
}
/** configs: [{dir, text}] ordered from the file's folder upward. relPath computed per dir. Returns merged props. */
export function resolveEditorConfig(filePath, configs) {
  const norm = filePath.replace(/\\/g, '/'); const chain = [];
  for (const c of configs) { const parsed = parseEditorConfig(c.text); chain.unshift({ dir: c.dir.replace(/\\/g, '/').replace(/\/$/, ''), parsed }); if (parsed.root) break; }
  const props = {};
  for (const { dir, parsed } of chain) {
    const rel = norm.startsWith(dir + '/') ? norm.slice(dir.length + 1) : norm.split('/').pop();
    for (const s of parsed.sections) if (ecGlobToRegExp(s.glob).test(rel)) Object.assign(props, s.props);
  }
  return props;
}
