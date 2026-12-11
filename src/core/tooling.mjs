// User tools (FR-X01..X03): argument macros and output parsing.

/** Expand $(Name) macros. Unknown macros are left intact. */
export function expandArgs(template, ctx) {
  const path = ctx.filePath || '';
  const sep = path.includes('\\') ? '\\' : '/';
  const dir = path ? path.slice(0, path.lastIndexOf(sep)) : '';
  const name = path ? path.slice(path.lastIndexOf(sep) + 1) : '';
  const dot = name.lastIndexOf('.');
  const vars = {
    FilePath: path, FileDir: dir, FileName: name,
    FileNameNoExt: dot > 0 ? name.slice(0, dot) : name, FileExt: dot > 0 ? name.slice(dot + 1) : '',
    CurLine: String(ctx.line ?? ''), CurCol: String(ctx.column ?? ''), CurWord: ctx.word ?? '',
    SelText: ctx.selection ?? '', CurLineText: ctx.lineText ?? '', WorkspaceDir: ctx.workspaceDir ?? '',
  };
  return template.replace(/\$\((\w+)\)/g, (m, k) => (k in vars ? vars[k] : m));
}

/** Split a command line into argv honouring double quotes (Windows-style). */
export function splitCommandLine(cmd) {
  const out = []; let cur = ''; let q = false; let had = false;
  for (let i = 0; i < cmd.length; i++) {
    const c = cmd[i];
    if (c === '"') { q = !q; had = true; continue; }
    if (!q && /\s/.test(c)) { if (cur || had) { out.push(cur); cur = ''; had = false; } continue; }
    cur += c;
  }
  if (cur || had) out.push(cur);
  return out;
}

// Default patterns: MSVC/C#  file(12,5): …   gcc/tsc/eslint/python-ish  file:12:5: …   Python  File "x.py", line 12
export const DEFAULT_OUTPUT_PATTERNS = [
  { re: /^\s*(?:File\s+)?"([^"]+)",\s+line\s+(\d+)/, file: 1, line: 2 },
  { re: /^\s*((?:[A-Za-z]:)?[^:(\s][^:(]*?)\((\d+)(?:,(\d+))?\)\s*:/, file: 1, line: 2, column: 3 },
  { re: /^\s*((?:[A-Za-z]:)?[^:\s][^:]*?):(\d+)(?::(\d+))?(?::|\s|$)/, file: 1, line: 2, column: 3 },
  { re: /\bat\s+.*\(((?:[A-Za-z]:)?[^():]+):(\d+):(\d+)\)/, file: 1, line: 2, column: 3 },
];

/** Parse a single output line for a file location. `custom` = user regex string with groups (file,line[,col]). */
export function parseOutputLine(line, custom = null) {
  const patterns = custom ? [{ re: new RegExp(custom), file: 1, line: 2, column: 3 }] : DEFAULT_OUTPUT_PATTERNS;
  for (const p of patterns) {
    const m = line.match(p.re);
    if (m && m[p.file] && m[p.line]) {
      const file = m[p.file].trim();
      if (/^(https?|ftp)$/i.test(file) || /^\d+$/.test(file)) continue;
      return { file, line: parseInt(m[p.line], 10), column: m[p.column] ? parseInt(m[p.column], 10) : 1 };
    }
  }
  return null;
}

export const DEFAULT_TOOLS = [
  { id: 'python', name: 'Run Python file', command: 'python "$(FilePath)"', cwd: '$(FileDir)', action: 'output', saveFirst: true },
  { id: 'node', name: 'Run Node.js file', command: 'node "$(FilePath)"', cwd: '$(FileDir)', action: 'output', saveFirst: true },
  { id: 'javac', name: 'Compile Java file', command: 'javac "$(FileName)"', cwd: '$(FileDir)', action: 'output', saveFirst: true },
  { id: 'sortfilter', name: 'Filter selection through sort', command: 'sort', cwd: '$(FileDir)', action: 'filter', saveFirst: false },
];
