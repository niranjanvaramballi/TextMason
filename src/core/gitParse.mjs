// Parsers for Git plumbing output (FR-GIT-001..008). Pure; the main process runs the user's installed `git`.

const CONFLICT = new Set(['DD', 'AU', 'UD', 'UA', 'DU', 'AA', 'UU']);
const LABEL = { M: 'modified', A: 'added', D: 'deleted', R: 'renamed', C: 'copied', T: 'type changed', U: 'conflict', '?': 'untracked', '!': 'ignored' };

/** `git status --porcelain=v1 -z` -> [{path, orig, x, y, staged, unstaged, conflict, untracked, label}] */
export function parseStatusZ(out) {
  const parts = out.split('\0'); const files = [];
  for (let n = 0; n < parts.length; n++) {
    const e = parts[n]; if (e.length < 4 || e.startsWith('## ')) continue;
    const x = e[0]; const y = e[1]; const path = e.slice(3); let orig = null;
    if (x === 'R' || x === 'C') orig = parts[++n] || null;
    const xy = x + y; const conflict = CONFLICT.has(xy); const untracked = xy === '??';
    files.push({ path, orig, x, y, conflict, untracked, staged: !conflict && !untracked && x !== ' ' && x !== '!', unstaged: !conflict && xy !== '!!' && (untracked || y !== ' '), label: LABEL[conflict ? 'U' : untracked ? '?' : y !== ' ' ? y : x] || xy });
  }
  return files;
}

export const LOG_FORMAT = '%H%x1f%h%x1f%an%x1f%aI%x1f%s%x1e';
/** `git log --format=LOG_FORMAT` -> [{hash, short, author, date, subject}] */
export function parseLog(out) {
  return out.split('\x1e').map((r) => r.replace(/^\s+/, '')).filter(Boolean).map((r) => { const [hash, short, author, date, subject] = r.split('\x1f'); return { hash, short, author, date, subject: subject ?? '' }; });
}

/** `git diff --name-status -z` -> [{status, path, orig}] */
export function parseNameStatusZ(out) {
  const p = out.split('\0'); const files = [];
  for (let n = 0; n < p.length; n++) {
    const s = p[n]; if (!s) continue;
    if (s[0] === 'R' || s[0] === 'C') { files.push({ status: s[0], orig: p[n + 1], path: p[n + 2] }); n += 2; } else { files.push({ status: s[0], orig: null, path: p[n + 1] }); n += 1; }
  }
  return files;
}

export const BRANCH_FORMAT = '%(refname)%1f%(HEAD)';
/** `git branch -a --format=BRANCH_FORMAT` -> [{name, current, remote}] */
export function parseBranches(out) {
  return out.split('\n').filter(Boolean).map((l) => l.split('\x1f')).filter(([ref]) => ref.startsWith('refs/') && !/^refs\/remotes\/[^/]+\/HEAD$/.test(ref))
    .map(([ref, head]) => ({ name: ref.replace(/^refs\/(heads|remotes)\//, ''), current: head === '*', remote: ref.startsWith('refs/remotes/') }));
}

/** Revision names that are safe to pass to git as arguments (no options, no ranges, no pathspec). */
export const isSafeRev = (rev) => typeof rev === 'string' && rev.length > 0 && rev.length < 256 && /^[\p{L}\p{N}_./@{}~^-]+$/u.test(rev) && !/^[-^/]/.test(rev) && !rev.includes('..') && !rev.includes('@{-');
