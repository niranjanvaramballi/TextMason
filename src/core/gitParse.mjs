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

// Log-style formats are used with -z: every field ends at a NUL, which no commit message can contain, so a message
// cannot forge fields. Records whose hash is not a full SHA-1/SHA-256 are dropped, and hashes are unique.
const HASH = /^[0-9a-f]{40}(?:[0-9a-f]{24})?$/;
function recordsZ(out, n) {
  const t = String(out).split('\0'); const rows = []; const seen = new Set();
  for (let i = 0; i + n <= t.length; i += n) { const r = t.slice(i, i + n); r[0] = r[0].replace(/^\n/, ''); if (HASH.test(r[0]) && !seen.has(r[0])) { seen.add(r[0]); rows.push(r); } }
  return rows;
}
export const LOG_FORMAT = '%H%x00%h%x00%an%x00%aI%x00%s';
/** `git log -z --format=LOG_FORMAT` -> [{hash, short, author, date, subject}] */
export function parseLog(out) {
  return recordsZ(out, 5).map(([hash, short, author, date, subject]) => ({ hash, short, author, date, subject }));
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

/** Branch names git accepts (a subset of `git check-ref-format --branch`), never an option. */
export const isSafeRefName = (name) => typeof name === 'string' && name.length > 0 && name.length < 200 && /^[\p{L}\p{N}_./-]+$/u.test(name)
  && !/^[-./]|[./]$|\.\.|\/\/|\/\.|\.lock$|\.lock\//.test(name) && name !== 'HEAD';

export const isSafeRemoteName = (name) => typeof name === 'string' && /^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$/.test(name) && !name.endsWith('.lock');

/** Remote URLs and local paths; `ext::` transports and option-looking values are refused. */
// Also refused: transport helpers (`name::address`), an embedded password, and characters that a Windows
// command line would interpret ("%^&|<> and control characters) because Git puts the host into credential prompts.
export const isSafeRemoteUrl = (url) => typeof url === 'string' && url.length > 0 && url.length < 2048 && !/^-|^[a-z][a-z0-9+.-]*::|["%^&|<>`\x00-\x1f\x7f]/i.test(url)
  && !/^[a-z][a-z0-9+.-]*:\/\/[^/@]*:[^/@]*@/i.test(url);

export const TRACK_FORMAT = '%(upstream:short)%1f%(upstream:track,nobracket)';
/** `git for-each-ref --format=TRACK_FORMAT refs/heads/<branch>` -> {upstream, ahead, behind, gone} */
export function parseTracking(out) {
  const [upstream = '', track = ''] = String(out).replace(/\n$/, '').split('\x1f');
  const n = (k) => Number((track.match(new RegExp(`${k} (\\d+)`)) || [])[1] || 0);
  return { upstream: upstream || null, ahead: n('ahead'), behind: n('behind'), gone: track === 'gone' };
}

export const GRAPH_FORMAT = '%H%x00%P%x00%D%x00%an%x00%ae%x00%aI%x00%s';
/** `git log -z --format=GRAPH_FORMAT` -> [{hash, short, parents, refs, author, email, date, subject}] */
export function parseGraphLog(out) {
  return recordsZ(out, 7).map(([hash, parents, refs, author, email, date, subject]) => ({ hash, short: hash.slice(0, 7), parents: parents ? parents.split(' ').filter((h) => HASH.test(h)) : [], refs: refs ? refs.split(', ').map((x) => x.replace(/^tag: /, 'tag:')) : [], author, email, date, subject }));
}

/** `git show -s -z --format=%H%x00%B <hashes>` -> {hash: message} */
export const parseMessages = (out) => Object.fromEntries(recordsZ(out, 2).map(([h, body]) => [h, body.trim()]));

/** `git blame --porcelain` -> [{line, hash, author, email, time, summary}] (one entry per final line, 1-based). */
export function parseBlame(out) {
  const commits = new Map(); const lines = []; let cur = null;
  for (const l of out.split('\n')) {
    if (l.startsWith('\t')) { lines.push({ line: cur.line, ...cur.c }); continue; }
    const head = l.match(/^([0-9a-f]{40}(?:[0-9a-f]{24})?) \d+ (\d+)/);
    if (head) {
      if (!commits.has(head[1])) commits.set(head[1], { hash: head[1], author: '', email: '', time: 0, summary: '' });
      cur = { line: Number(head[2]), c: commits.get(head[1]) }; continue;
    }
    const sp = l.indexOf(' '); const k = l.slice(0, sp); const v = l.slice(sp + 1);
    if (!cur) continue;
    if (k === 'author') cur.c.author = v; else if (k === 'author-mail') cur.c.email = v.replace(/^<|>$/g, '');
    else if (k === 'author-time') cur.c.time = Number(v); else if (k === 'summary') cur.c.summary = v;
  }
  return lines;
}

export const STASH_FORMAT = '%H%x00%gd%x00%gs%x00%aI';
/** `git stash list -z --format=STASH_FORMAT` -> [{index, ref, hash, message, date}] */
export function parseStashList(out) {
  return recordsZ(out, 4).filter(([, ref]) => /^stash@\{\d+\}$/.test(ref)).map(([hash, ref, message, date]) => ({ index: Number(ref.slice(7, -1)), ref, hash, message, date }));
}

export const TAG_FORMAT = '%(refname:short)%00%(objecttype)%00%(contents:subject)';
/** `git for-each-ref refs/tags --format=TAG_FORMAT` -> [{name, annotated, subject}] */
export function parseTags(out) {
  return out.split('\n').filter(Boolean).map((l) => { const [name, type, subject] = l.split('\0'); return { name, annotated: type === 'tag', subject: type === 'tag' ? subject : '' }; });
}

/** A URL without the password part of user:password@ (stored credentials never reach the renderer). */
export const maskUrl = (u) => String(u).replace(/^([a-z][a-z0-9+.-]*:\/\/[^/@:]*):[^/@]*@/i, '$1:***@');
/** `git remote -v` -> [{name, fetchUrl, pushUrl}] with passwords masked */
export function parseRemotes(out) {
  const map = new Map();
  for (const l of out.split('\n')) {
    const m = l.match(/^(\S+)\t(.+) \((fetch|push)\)$/); if (!m) continue;
    const r = map.get(m[1]) || { name: m[1], fetchUrl: '', pushUrl: '' }; r[m[3] === 'fetch' ? 'fetchUrl' : 'pushUrl'] = maskUrl(m[2]); map.set(m[1], r);
  }
  return [...map.values()];
}

const C_ESCAPES = { a: 7, b: 8, t: 9, n: 10, v: 11, f: 12, r: 13, '"': 34, '\\': 92 };
/** Undo Git's C-style quoting of unusual path names ("a\tb", octal UTF-8 bytes). */
export function unquotePath(p) {
  if (!p.startsWith('"') || !p.endsWith('"') || p.length < 2) return p;
  const bytes = []; const s = p.slice(1, -1);
  for (let i = 0; i < s.length; i++) {
    if (s[i] !== '\\') { const ch = String.fromCodePoint(s.codePointAt(i)); bytes.push(...new TextEncoder().encode(ch)); i += ch.length - 1; continue; }
    const c = s[++i];
    if (/[0-7]/.test(c)) { bytes.push(parseInt(s.slice(i, i + 3), 8)); i += 2; } else bytes.push(C_ESCAPES[c] ?? c.charCodeAt(0));
  }
  return new TextDecoder().decode(new Uint8Array(bytes));
}
/** `git clean -n` -> paths that would be removed */
export const parseCleanPreview = (out) => out.split('\n').map((l) => l.match(/^Would remove (.+)$/)?.[1]).filter(Boolean).map(unquotePath);

/** Split a command line into arguments without a shell: whitespace separates, '…' is literal, "…" honours \" and \\. */
export function splitArgs(line) {
  const out = []; let cur = ''; let has = false; let q = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (q === "'") { if (c === "'") q = null; else cur += c; continue; }
    if (q === '"') { if (c === '"') q = null; else if (c === '\\' && (line[i + 1] === '"' || line[i + 1] === '\\')) cur += line[++i]; else cur += c; continue; }
    if (c === "'" || c === '"') { q = c; has = true; } else if (/\s/.test(c)) { if (has) out.push(cur); cur = ''; has = false; } else { cur += c; has = true; }
  }
  if (q) throw new Error(`Unterminated ${q} quote`);
  if (has) out.push(cur);
  return out;
}

const TTY_COMMANDS = new Set(['gui', 'citool', 'gitk', 'difftool', 'mergetool', 'help', 'credential', 'daemon', 'instaweb', 'shell', 'web--browse']);
const INTERACTIVE = { add: ['-i', '--interactive', '-p', '--patch', '-e', '--edit'], checkout: ['-p', '--patch'], reset: ['-p', '--patch'], restore: ['-p', '--patch'], stash: ['-p', '--patch'],
  commit: ['-p', '--patch', '--interactive', '-e', '--edit'], rebase: ['-i', '--interactive', '--edit-todo'], clean: ['-i', '--interactive'], am: ['-i', '--interactive'], merge: ['-e', '--edit'], tag: ['-e', '--edit'] };
const MESSAGE_GIVEN = /^(-[a-zA-Z]*m.*|--message(=.*)?|-F.*|--file(=.*)?|-C.*|--reuse-message(=.*)?|--no-edit|--fixup(=.*)?)$/;
/** Why a `git <args>` command cannot run without a terminal, or null when it can. */
export function ttyOnlyReason(args) {
  const at = args.findIndex((a) => !a.startsWith('-'));
  if (at < 0) return 'Type a Git subcommand, for example: log --oneline -5';
  const sub = args[at]; const rest = args.slice(at + 1);
  if (TTY_COMMANDS.has(sub)) return `"git ${sub}" opens an interactive program.`;
  if (rest.some((a) => (INTERACTIVE[sub] || []).includes(a))) return `"git ${sub}" with an interactive option needs a terminal.`;
  if (sub === 'commit' && !rest.some((a) => MESSAGE_GIVEN.test(a))) return '"git commit" without -m opens an editor; use the commit box in Source Control.';
  if (sub === 'tag' && rest.some((a) => a === '-a' || a === '-s' || a === '--annotate') && !rest.some((a) => MESSAGE_GIVEN.test(a))) return 'An annotated tag without -m opens an editor.';
  return null;
}

const GLOBAL_OK = new Set(['--no-pager', '-P', '--no-replace-objects', '--literal-pathspecs']);
const REFUSED_COMMANDS = new Set(['config', 'clone', 'init', 'filter-branch', 'filter-repo', 'send-email', 'upload-pack', 'receive-pack', 'upload-archive', 'remote-ext', 'remote-fd', 'fast-import', 'bisect', 'var', 'hook', 'submodule', 'maintenance', 'worktree', 'bundle']);
const REFUSED_OPTION = /^(--exec(-path)?|--upload-pack|--receive-pack|--ext-diff|--extcmd|--tool|--open-files-in-pager|--config|--config-env|--template|--git-dir|--work-tree|--namespace|--super-prefix|--remote|--output|--sequence-editor)(=|$)/;
const SHORT_REFUSED = { rebase: /^-[a-zA-Z]*x/, fetch: /^-[a-zA-Z]*u/, pull: /^-[a-zA-Z]*u/, 'ls-remote': /^-[a-zA-Z]*u/, archive: /^-[a-zA-Z]*o/, 'format-patch': /^-[a-zA-Z]*o/, grep: /^-O/ };
/**
 * "Run Git Command…" accepts ordinary subcommands only: nothing that names a program to run, changes config,
 * points Git at another repository or writes outside it. Returns why `args` is refused, or null.
 */
export function rawRefusal(args) {
  const at = args.findIndex((a) => !a.startsWith('-'));
  const globals = at < 0 ? args : args.slice(0, at);
  const bad = globals.find((a) => !GLOBAL_OK.has(a));
  if (bad) return `The option ${bad} cannot be used here.`;
  if (at < 0) return null;
  const sub = args[at]; const rest = args.slice(at + 1);
  if (REFUSED_COMMANDS.has(sub) || sub.startsWith('credential')) return `"git ${sub}" cannot be run from TextMason; use the terminal.`;
  const opt = rest.find((a) => REFUSED_OPTION.test(a) || SHORT_REFUSED[sub]?.test(a));
  if (opt) return `The option ${opt} cannot be used here: it can make Git run another program or write outside the repository.`;
  return null;
}

export const REBASE_ACTIONS = ['pick', 'reword', 'edit', 'squash', 'fixup', 'drop'];
/** Interactive rebase todo text from [{action, hash, subject}] (oldest first). */
export function buildTodo(items) {
  if (!Array.isArray(items) || !items.length) throw new Error('The rebase plan is empty');
  const lines = items.map((it, i) => {
    if (!REBASE_ACTIONS.includes(it.action)) throw new Error(`Unknown rebase action: ${it.action}`);
    if (!/^[0-9a-f]{7,64}$/.test(it.hash)) throw new Error(`Invalid commit: ${String(it.hash).slice(0, 40)}`);
    if (i === items.findIndex((x) => x.action !== 'drop') && (it.action === 'squash' || it.action === 'fixup')) throw new Error('The first kept commit cannot be squashed or fixed up: there is no earlier commit to combine it with');
    return `${it.action} ${it.hash} ${String(it.subject || '').replace(/[\r\n]+/g, ' ')}`;
  });
  return lines.join('\n') + '\n';
}
