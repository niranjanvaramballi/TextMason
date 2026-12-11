// File locations in terminal output (FR-X04): `path:line[:col]`, `path(line[,col])` and Python tracebacks.

// A path token starts at a token boundary (so `https://host:80` and timestamps never match) and has a letter.
const PATH = String.raw`(?<![\w.~@+\-\\/:])((?:\b[A-Za-z]:)?[\w.~@+\-\\/]*[A-Za-z][\w.~@+\-\\/]*)`;
const COLON = new RegExp(PATH + String.raw`:(\d+)(?::(\d+))?`, 'g');
const PAREN = new RegExp(PATH + String.raw`\((\d+)(?:,\s*(\d+))?\)`, 'g');
const PYTHON = /File "([^"]+)", line (\d+)/g;

const looksLikeFile = (p) => /[\\/]/.test(p) || /\.[A-Za-z0-9]+$/.test(p);

/** Returns [{ start, end, text, file, line, column }] with `end` exclusive, sorted by start, non-overlapping. */
export function findTermLinks(text) {
  const out = [];
  const take = (re, check) => {
    for (const m of text.matchAll(re)) {
      if (check && !looksLikeFile(m[1])) continue;
      const start = m.index; const end = start + m[0].length;
      if (out.some((l) => start < l.end && end > l.start)) continue;
      out.push({ start, end, text: m[0], file: m[1], line: +m[2], column: m[3] ? +m[3] : 1 });
    }
  };
  take(PYTHON, false); take(COLON, true); take(PAREN, true);
  return out.sort((a, b) => a.start - b.start);
}

/** Absolute path for a link target, resolved against the terminal's working folder and home. */
export function resolveTermPath(file, { cwd, home, windows }) {
  const sep = windows ? '\\' : '/';
  if (/^([A-Za-z]:[\\/]|\\\\)/.test(file) || (!windows && file.startsWith('/'))) return file;
  if (/^~[\\/]/.test(file) && home) return home + sep + file.slice(2);
  if (!cwd) return null;
  return cwd.replace(/[\\/]+$/, '') + sep + file.replace(/^\.[\\/]/, '');
}

/** Folder announced by a shell through OSC 7 (`file://host/path`), or null. */
export function osc7Path(data) {
  const m = /^file:\/\/[^/]*(\/.*)$/.exec(data); if (!m) return null;
  try { return decodeURIComponent(m[1]).replace(/^\/([A-Za-z]:)/, '$1'); } catch { return null; }
}
