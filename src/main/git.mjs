// Git integration service (FR-GIT). Runs the user's installed `git` with argument arrays (never a shell).
// Without workspace trust only reads run, with every program a repository's config can name switched off
// (hooks, fsmonitor, filters, textconv, external diff, submodules). Everything else — staging, blame, all
// writes — first needs trust (a dialog shown by the main process) and then runs with the user's normal config.
// Pathspecs are literal, revisions and names are validated and file paths must resolve inside the repository.
import { execFile as nodeExecFile, spawn as nodeSpawn } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import {
  parseStatusZ, parseLog, parseNameStatusZ, parseBranches, parseTracking, parseGraphLog, parseBlame, parseMessages, parseStashList, parseTags, parseRemotes, parseCleanPreview,
  isSafeRev, isSafeRefName, isSafeRemoteName, isSafeRemoteUrl, ttyOnlyReason, rawRefusal, buildTodo,
  LOG_FORMAT, BRANCH_FORMAT, TRACK_FORMAT, GRAPH_FORMAT, STASH_FORMAT, TAG_FORMAT,
} from '../core/gitParse.mjs';
import { layoutGraph } from '../core/gitGraph.mjs';
import { decode } from '../core/encoding.mjs';
import { killTree } from './processes.mjs';

const FORMAT_CONFIG = ['-c', 'core.quotepath=off', '-c', 'color.ui=false', '-c', 'core.pager=cat'];
// A cloned repository's .git/config must not be able to run programs when TextMason only reads it.
const SAFE_CONFIG = [...FORMAT_CONFIG, '-c', 'core.fsmonitor=false', '-c', `core.hooksPath=${process.platform === 'win32' ? 'NUL' : '/dev/null'}`,
  '-c', 'protocol.ext.allow=never', '-c', 'core.sshCommand=', '-c', 'diff.external=', '-c', 'log.showSignature=false', '-c', 'gpg.program='];
// Messages are matched in English, so translations are switched off.
const BASE_ENV = { GIT_TERMINAL_PROMPT: '0', GIT_LITERAL_PATHSPECS: '1', LC_ALL: 'C', LANGUAGE: '' };
const DRIVERS = '^(filter|diff)\\..+\\.(clean|smudge|process|textconv|command)$';
const NO_TRUST = { request: async () => false, isTrusted: async () => false };
const MAX_SHOW = 32 * 1024 * 1024;
const CONFLICT = /^CONFLICT |could not apply|Resolve all conflicts|after resolving the conflicts|fix conflicts and then commit|unmerged files|unresolved conflict/m;
const MESSAGES_FILE = 'textmason-rebase-messages.json';

/** git's own message: stderr (or stdout), without hint lines, at most 15 lines. */
export const gitMessage = (stderr, stdout, code) => (String(stderr || '').trim() || String(stdout || '').trim() || `git exited with code ${code}`)
  .split('\n').filter((l) => !l.startsWith('hint:')).slice(0, 15).join('\n').trim();

/** trust: {isTrusted(dir), request(dir, reason)} — the app's workspace trust service (src/main/trust.mjs). */
/**
 * bin: the Git executable, or a function returning it (null when Git cannot be found). onMissing: called when the
 * executable could not be started, so the caller can look for it again. missingHint: what to tell the user then.
 */
export function createGit({ execFile = nodeExecFile, spawn = nodeSpawn, bin = 'git', trust = NO_TRUST, askpass = null, onProgress = () => {}, onMissing = () => {}, missingHint = '' } = {}) {
  const missing = () => Object.assign(new Error(['Git was not found.', missingHint].filter(Boolean).join(' ')), { code: 'ENOGIT' });
  const binary = () => { const b = typeof bin === 'function' ? bin() : bin; if (!b) throw missing(); return b; };
  const notStarted = (e) => { if (e.code !== 'ENOENT') return e; onMissing(); return missing(); };
  const run = (cwd, args, { buffer = false, config = [] } = {}) => new Promise((resolve, reject) => {
    let b; try { b = binary(); } catch (e) { return reject(e); }
    execFile(b, [...SAFE_CONFIG, ...config, ...args], { cwd, maxBuffer: 64 * 1024 * 1024, windowsHide: true, encoding: buffer ? 'buffer' : 'utf8', env: { ...process.env, ...BASE_ENV, GIT_OPTIONAL_LOCKS: '0' } }, (err, stdout, stderr) => {
      if (err) { if (err.code === 'ENOENT') return reject(notStarted(err)); const e = new Error(String(stderr || err.message).trim().split('\n')[0] || 'git failed'); e.code = err.code; return reject(e); }
      resolve(stdout);
    });
  });
  const ops = new Map(); let opSeq = 0;
  /** Spawned git with stdin, progress events and cancellation. Resolves {code, stdout, stderr}; rejects on failure unless allowFail. */
  const proc = (cwd, args, { config = SAFE_CONFIG, env = {}, input = null, title = null, allowFail = false } = {}) => new Promise((resolve, reject) => {
    let b; try { b = binary(); } catch (e) { return reject(e); }
    const op = ++opSeq; let stdout = ''; let stderr = ''; let cancelled = false; let settled = false;
    const child = spawn(b, [...config, ...args], { cwd, windowsHide: true, detached: process.platform !== 'win32', env: { ...process.env, ...BASE_ENV, ...env } });
    ops.set(op, () => { cancelled = true; killTree(child); });
    if (title) onProgress({ op, title, state: 'start' });
    const done = (fn) => { if (settled) return; settled = true; ops.delete(op); if (title) onProgress({ op, state: 'end' }); fn(); };
    child.stdout.setEncoding('utf8'); child.stderr.setEncoding('utf8');
    child.stdout.on('data', (d) => { stdout += d; });
    child.stderr.on('data', (d) => { stderr += d; if (title) { const line = d.split(/[\r\n]+/).filter((l) => l.trim()).pop(); if (line) onProgress({ op, state: 'progress', text: line.trim() }); } });
    child.on('error', (e) => done(() => reject(e.code === 'ENOENT' ? notStarted(e) : Object.assign(new Error(e.message), { code: e.code }))));
    child.on('close', (code) => done(() => {
      if (cancelled) return reject(Object.assign(new Error('Cancelled'), { cancelled: true }));
      if (code === 0 || allowFail) return resolve({ code, stdout, stderr });
      reject(Object.assign(new Error(gitMessage(stderr, stdout, code)), { code, stdout, stderr, conflict: CONFLICT.test(stdout + '\n' + stderr) }));
    }));
    child.stdin.on('error', () => {});
    child.stdin.end(input ?? undefined);
  });

  // ---- workspace trust
  const real = (p) => { try { return fs.realpathSync.native(p); } catch { return path.resolve(p); } };
  const gate = async (root, reason) => { if (!(await trust.request(root, reason))) throw new Error(`[untrusted] This needs you to trust the repository first: ${root}`); };
  /** Untrusted reads: `-c <driver>=` for every filter/diff program the repository's own config names (an empty value turns it off). */
  const neutral = new Map();
  const neutralConfig = async (root) => {
    if (await trust.isTrusted(root)) return [];
    const hit = neutral.get(root); if (hit && Date.now() - hit.at < 3000) return hit.args;
    const out = await run(root, ['config', '--local', '--includes', '--get-regexp', DRIVERS]).catch(() => '');
    const keys = out.split('\n').filter(Boolean).map((l) => l.split(' ')[0]);
    if (keys.some((k) => k.includes('='))) throw new Error('[untrusted] This repository\'s configuration can only be read after you trust it.');
    const args = keys.flatMap((k) => ['-c', `${k}=`]); neutral.set(root, { at: Date.now(), args });
    return args;
  };
  // write operations on one repository run one at a time
  const locks = new Map();
  const locked = (root, fn) => {
    const k = real(root); const prev = locks.get(k) || Promise.resolve();
    const next = prev.then(fn, fn); const tail = next.catch(() => {}); locks.set(k, tail);
    tail.then(() => { if (locks.get(k) === tail) locks.delete(k); });
    return next;
  };

  /** A repository-changing operation: needs trust; runs with the user's config, askpass and progress. */
  const write = async (root, args, { title = `git ${args[0]}`, conflictOk = false, rebaseTodo = null, messagesFile = null, gitDir = null, input = null, allowFail = false, env = {} } = {}) => {
    await gate(root, `TextMason is about to run "git ${args[0]}" here.`);
    return locked(root, async () => {
      const pass = askpass ? await askpass.env({ rebaseTodo, messagesFile, gitDir }) : { env: {}, release() {} };
      try {
        const r = await proc(root, args, { config: FORMAT_CONFIG, env: { GIT_EDITOR: ':', ...env, ...pass.env }, title, input, allowFail });
        return { ok: r.code === 0, conflict: false, code: r.code, output: (r.stdout + r.stderr).trim(), stdout: r.stdout, stderr: r.stderr };
      } catch (e) {
        if (conflictOk && e.conflict) return { ok: false, conflict: true, output: (e.stdout + e.stderr).trim() };
        throw e;
      } finally { pass.release(); }
    });
  };

  const rev = (r) => { if (!isSafeRev(r)) throw new Error(`Invalid revision: ${String(r).slice(0, 40)}`); return r; };
  const refName = (n) => { if (!isSafeRefName(n)) throw new Error(`Invalid name: ${String(n).slice(0, 60)}`); return n; };
  const remoteName = (n) => { if (!isSafeRemoteName(n)) throw new Error(`Invalid remote name: ${String(n).slice(0, 60)}`); return n; };
  const url = (u) => { if (!isSafeRemoteUrl(u)) throw new Error('Invalid remote URL'); return u; };
  const oneOf = (v, list, what) => { if (!list.includes(v)) throw new Error(`Invalid ${what}: ${String(v).slice(0, 30)}`); return v; };
  const stashRef = (i) => { const n = Number(i); if (!Number.isInteger(n) || n < 0) throw new Error(`Invalid stash index: ${i}`); return `stash@{${n}}`; };
  const rel = (root, p) => {
    const abs = path.resolve(root, String(p));
    const r = path.relative(real(root), path.join(real(path.dirname(abs)), path.basename(abs)));
    if (!r || r === '..' || r.startsWith('..' + path.sep) || path.isAbsolute(r)) throw new Error('Path is outside the repository');
    return r.split(path.sep).join('/');
  };
  const stageNo = (n) => { const k = Number(n); if (![0, 1, 2, 3].includes(k) || n === '' || n === true) throw new Error(`Invalid merge stage: ${n}`); return k; };
  const gitDir = async (root) => path.resolve(root, (await run(root, ['rev-parse', '--absolute-git-dir'])).trim());
  const currentBranch = (root) => run(root, ['symbolic-ref', '--short', '-q', 'HEAD']).then((b) => b.trim(), () => null);
  const tracking = async (root, branch) => (branch ? parseTracking(await run(root, ['for-each-ref', `--format=${TRACK_FORMAT}`, `refs/heads/${branch}`])) : { upstream: null, ahead: 0, behind: 0, gone: false });
  const exists = (root, ref) => run(root, ['show-ref', '--verify', '-q', ref]).then(() => true, () => false);
  const remotes = async (root) => parseRemotes(await run(root, ['remote', '-v']));
  const inProgress = (dir) => {
    const has = (f) => fs.existsSync(path.join(dir, f));
    return has('rebase-merge') || has('rebase-apply') ? 'rebase' : has('MERGE_HEAD') ? 'merge' : has('CHERRY_PICK_HEAD') ? 'cherry-pick' : has('REVERT_HEAD') ? 'revert' : null;
  };

  const api = {
    run,
    cancel(op) { const k = ops.get(Number(op)); if (k) k(); return !!k; },

    /** Repository top-level for a folder or file, or null when it is not in a repository. Rejects (code ENOGIT) when Git is missing. */
    async root(p) {
      let dir = p; try { if (!fs.statSync(p).isDirectory()) dir = path.dirname(p); } catch { return null; }
      try { return path.resolve((await run(dir, ['rev-parse', '--show-toplevel'])).trim()); } catch (e) { if (e.code === 'ENOGIT') throw e; return null; }
    },
    async status(root) {
      const branchOf = () => run(root, ['symbolic-ref', '--short', '-q', 'HEAD']).catch(() => run(root, ['rev-parse', '--short', 'HEAD']).then((h) => `(detached ${h.trim()})`)).catch(() => '(no branch)');
      const config = await neutralConfig(root); const subs = config.length || !(await trust.isTrusted(root)) ? ['--ignore-submodules=all'] : [];
      const [out, branch, dir, head] = await Promise.all([run(root, ['status', '--porcelain=v1', '-z', '-unormal', ...subs], { config }), branchOf(), gitDir(root).catch(() => null), currentBranch(root)]);
      const track = await tracking(root, head).catch(() => tracking(root, null));
      return { branch: branch.trim(), files: parseStatusZ(out), ...track, detached: !head, state: dir ? inProgress(dir) : null };
    },
    /** File text at a revision ('HEAD', a hash, a branch) or merge stage (1 base, 2 ours, 3 theirs). */
    async show(root, revision, file, stage = null) {
      const spec = stage != null ? `:${stageNo(stage)}:${rel(root, file)}` : `${rev(revision)}:${rel(root, file)}`;
      try {
        const size = Number(String(await run(root, ['cat-file', '-s', spec])).trim());
        if (size > MAX_SHOW) throw new Error(`File is too large to compare from Git (${Math.round(size / 1048576)} MB)`);
        const buf = await run(root, ['cat-file', 'blob', spec], { buffer: true });
        if (buf.subarray(0, 8000).includes(0)) throw new Error('Binary file: Git revisions of binary files cannot be compared as text');
        return decode(buf).text;
      } catch (e) { if (/exists on disk, but not in|does not exist|bad revision|invalid object|not a valid object name|path .* is in the index, but not at stage/i.test(e.message)) return null; throw e; }
    },
    async log(root, file = null, max = 200) {
      const args = ['log', '-z', `--max-count=${Math.min(Math.max(1, Number(max) || 200), 5000)}`, `--format=${LOG_FORMAT}`];
      if (file) args.push('--follow', '--', rel(root, file));
      try { return parseLog(await run(root, args)); } catch (e) { if (/does not have any commits/i.test(e.message)) return []; throw e; }
    },
    async branches(root) { return parseBranches(await run(root, ['branch', '-a', `--format=${BRANCH_FORMAT}`])); },
    async diffNames(root, a, b) { return parseNameStatusZ(await run(root, ['diff', '--name-status', '-z', '-M', '--no-textconv', '--no-ext-diff', '--ignore-submodules=all', rev(a), rev(b), '--'])); },
    // staging runs the repository's clean filters, so it needs trust
    async stage(root, files) { const list = (files || []).map((f) => rel(root, f)); if (list.length) await write(root, ['add', '--', ...list], { title: null }); return true; },
    async unstage(root, files) {
      const list = (files || []).map((f) => rel(root, f)); if (!list.length) return true;
      const hasHead = await run(root, ['rev-parse', '--verify', '-q', 'HEAD']).then(() => true, () => false);
      await write(root, hasHead ? ['restore', '--staged', '--', ...list] : ['rm', '--cached', '-q', '--', ...list], { title: null }); // no commits yet: nothing to restore from
      return true;
    },

    // ---- commit
    async commit(root, { message = '', amend = false, signoff = false, all = false } = {}) {
      const msg = String(message);
      if (!msg.trim() && !amend) throw new Error('Type a commit message first.');
      if (all) await write(root, ['add', '-A'], { title: null });
      const args = ['commit', '--cleanup=strip'];
      if (amend) args.push('--amend');
      if (signoff) args.push('--signoff');
      args.push(...(msg.trim() ? ['--file=-'] : ['--no-edit']));
      return write(root, args, { title: amend ? 'Amending commit' : 'Committing', input: msg.trim() ? msg : null });
    },

    // ---- sync
    async fetch(root, { remote = null, all = false, prune = false } = {}) {
      const args = ['fetch', '--progress'];
      if (prune) args.push('--prune');
      if (all) args.push('--all'); else if (remote) args.push(remoteName(remote));
      return write(root, args, { title: 'Fetching' });
    },
    async pull(root, { rebase = false } = {}) {
      return write(root, ['pull', '--progress', rebase ? '--rebase' : '--no-rebase'], { title: 'Pulling', conflictOk: true });
    },
    async push(root, { remote = null, force = false, setUpstream = false, tags = false } = {}) {
      const branch = await currentBranch(root); if (!branch) throw new Error('HEAD is detached: check out a branch to push it.');
      const t = await tracking(root, branch);
      const args = ['push', '--progress', ...(force ? ['--force-with-lease'] : []), ...(tags ? ['--follow-tags'] : [])];
      if (!t.upstream || setUpstream || t.gone) {
        const rs = await remotes(root); const name = remote ? remoteName(remote) : (rs.find((r) => r.name === 'origin') || rs[0])?.name;
        if (!name) throw new Error('This repository has no remote. Add one with "Git: Add Remote…".');
        args.push('--set-upstream', name, `refs/heads/${branch}:refs/heads/${branch}`);
      }
      return write(root, args, { title: t.upstream && !setUpstream ? 'Pushing' : `Publishing ${branch}` });
    },
    tracking: async (root) => tracking(root, await currentBranch(root)),
    remotes: (root) => remotes(root),

    // ---- branches
    async branchCreate(root, name, from = null, { checkout = true } = {}) {
      return write(root, checkout ? ['switch', '-c', refName(name), ...(from ? [rev(from)] : [])] : ['branch', refName(name), ...(from ? [rev(from)] : [])], { title: `Creating ${name}` });
    },
    async checkout(root, ref) {
      rev(ref);
      if (await exists(root, `refs/heads/${ref}`)) return write(root, ['switch', ref], { title: `Switching to ${ref}` });
      if (await exists(root, `refs/remotes/${ref}`)) {
        const local = ref.slice(ref.indexOf('/') + 1);
        if (await exists(root, `refs/heads/${local}`)) return write(root, ['switch', local], { title: `Switching to ${local}` });
        return write(root, ['switch', '-c', refName(local), '--track', ref], { title: `Switching to ${local}` });
      }
      return write(root, ['switch', '--detach', ref], { title: `Checking out ${ref}` });
    },
    branchRename: async (root, from, to) => write(root, ['branch', '-m', refName(from), refName(to)], { title: 'Renaming branch' }),
    branchDelete: async (root, name, force = false) => write(root, ['branch', force ? '-D' : '-d', refName(name)], { title: `Deleting ${name}` }),

    // ---- merge, rebase, cherry-pick, revert
    merge: async (root, ref, { noFf = false } = {}) => write(root, ['merge', '--no-edit', ...(noFf ? ['--no-ff'] : []), rev(ref)], { title: `Merging ${ref}`, conflictOk: true }),
    rebase: async (root, onto) => write(root, ['rebase', rev(onto)], { title: `Rebasing onto ${onto}`, conflictOk: true }),
    /** Commits that an interactive rebase onto `base` would replay, oldest first. */
    async rebasePlan(root, base) { return parseLog(await run(root, ['log', '-z', '--reverse', '--no-merges', `--format=${LOG_FORMAT}`, `${rev(base)}..HEAD`])); },
    /** Interactive rebase: items [{action, hash, subject}] in the new order; messages {hash: text} for reword. */
    async rebaseInteractive(root, base, items, messages = {}) {
      const todo = buildTodo(items); const dir = await gitDir(root); const file = path.join(dir, MESSAGES_FILE);
      fs.writeFileSync(file, JSON.stringify(Object.fromEntries(Object.entries(messages || {}).filter(([h, m]) => /^[0-9a-f]{7,64}$/.test(h) && typeof m === 'string' && m.trim()))));
      try { return await write(root, ['rebase', '-i', rev(base)], { title: 'Interactive rebase', conflictOk: true, rebaseTodo: todo, messagesFile: file, gitDir: dir }); }
      finally { if (!inProgress(dir)) fs.rmSync(file, { force: true }); }
    },
    /** continue / skip / abort the merge, rebase, cherry-pick or revert in progress. */
    async sequencer(root, kind, action) {
      oneOf(kind, ['merge', 'rebase', 'cherry-pick', 'revert'], 'operation'); oneOf(action, kind === 'merge' ? ['continue', 'abort'] : ['continue', 'skip', 'abort'], 'action');
      const dir = await gitDir(root); const file = path.join(dir, MESSAGES_FILE); const reword = kind === 'rebase' && fs.existsSync(file);
      try { return await write(root, [kind, `--${action}`], { title: `${kind} --${action}`, conflictOk: action !== 'abort', messagesFile: reword ? file : null, gitDir: dir }); }
      finally { if (reword && !inProgress(dir)) fs.rmSync(file, { force: true }); }
    },
    cherryPick: async (root, hash) => write(root, ['cherry-pick', rev(hash)], { title: 'Cherry-picking', conflictOk: true }),
    revert: async (root, hash) => write(root, ['revert', '--no-edit', rev(hash)], { title: 'Reverting', conflictOk: true }),
    reset: async (root, mode, ref = 'HEAD') => write(root, ['reset', `--${oneOf(mode, ['soft', 'mixed', 'hard'], 'reset mode')}`, rev(ref)], { title: `Reset --${mode}` }),

    // ---- stash
    stashPush: async (root, { message = '', includeUntracked = false } = {}) => write(root, ['stash', 'push', ...(includeUntracked ? ['--include-untracked'] : []), ...(String(message).trim() ? ['-m', String(message).trim()] : [])], { title: 'Stashing', env: { GIT_LITERAL_PATHSPECS: '0' } }), // stash -u uses pathspec magic internally
    async stashList(root) { return parseStashList(await run(root, ['stash', 'list', '-z', `--format=${STASH_FORMAT}`])); },
    stashApply: async (root, index, { pop = false } = {}) => write(root, ['stash', pop ? 'pop' : 'apply', stashRef(index)], { title: pop ? 'Popping stash' : 'Applying stash', conflictOk: true }),
    stashDrop: async (root, index) => write(root, ['stash', 'drop', stashRef(index)], { title: 'Dropping stash' }),

    // ---- tags and remotes
    async tags(root) { return parseTags(await run(root, ['for-each-ref', '--sort=-creatordate', `--format=${TAG_FORMAT}`, 'refs/tags'])); },
    tagCreate: async (root, name, ref = 'HEAD', message = '') => write(root, String(message).trim() ? ['tag', '-a', refName(name), '-m', String(message).trim(), rev(ref)] : ['tag', refName(name), rev(ref)], { title: `Tagging ${name}` }),
    tagDelete: async (root, name) => write(root, ['tag', '-d', refName(name)], { title: `Deleting tag ${name}` }),
    tagPush: async (root, name, remote = 'origin') => write(root, ['push', '--progress', remoteName(remote), `refs/tags/${refName(name)}`], { title: `Pushing tag ${name}` }),
    remoteAdd: async (root, name, u) => write(root, ['remote', 'add', '--', remoteName(name), url(u)], { title: null }),
    remoteRemove: async (root, name) => write(root, ['remote', 'remove', remoteName(name)], { title: null }),
    remoteRename: async (root, from, to) => write(root, ['remote', 'rename', remoteName(from), remoteName(to)], { title: null }),

    // ---- working tree
    async cleanPreview(root) { return parseCleanPreview(await run(root, ['clean', '-n', '-d'])); },
    /** Remove the given untracked paths; resolves with the paths that are really gone. */
    async clean(root, paths) {
      const list = (paths || []).map((p) => rel(root, p) + (/[\\/]$/.test(p) ? '/' : '')); if (!list.length) return { ok: true, removed: [] };
      await write(root, ['clean', '-f', '-d', '--', ...list], { title: 'Removing untracked files' });
      const left = new Set(await api.cleanPreview(root));
      return { ok: true, removed: list.filter((p) => !left.has(p)) };
    },
    /** Discard working-tree changes: tracked files go back to the index version; untracked files and folders are deleted. */
    async discard(root, files) {
      const list = (files || []).map((f) => rel(root, f)); if (!list.length) return { ok: true, restored: [], removed: [] };
      await gate(root, 'TextMason is about to discard changes here.');
      const st = parseStatusZ(await run(root, ['status', '--porcelain=v1', '-z', '-unormal', '--', ...list]));
      const bare = (p) => p.replace(/\/$/, '');
      const untracked = st.filter((f) => f.untracked).map((f) => bare(f.path));
      const tracked = list.filter((f) => !untracked.includes(f) && st.some((s) => !s.untracked && (s.path === f || s.path.startsWith(f + '/'))));
      if (tracked.length) await write(root, ['restore', '--worktree', '--', ...tracked], { title: 'Discarding changes' });
      if (untracked.length) await write(root, ['clean', '-f', '-d', '-q', '--', ...untracked], { title: 'Discarding changes' });
      return { ok: true, restored: tracked, removed: untracked.filter((p) => !fs.existsSync(path.join(root, p))) };
    },
    /** Clone `u` into parent/name. Returns its path; the new repository is not trusted until the user says so. */
    async clone(u, parent, name = null) {
      const target = path.resolve(String(parent), name ? path.basename(String(name)) : path.basename(String(url(u)).replace(/[\\/]+$/, '')).replace(/\.git$/, '') || 'repo');
      if (fs.existsSync(target) && fs.readdirSync(target).length) throw new Error(`The folder already exists and is not empty: ${target}`);
      fs.mkdirSync(path.dirname(target), { recursive: true });
      const pass = askpass ? await askpass.env() : { env: {}, release() {} };
      try { await proc(path.dirname(target), ['clone', '--progress', '--', u, target], { config: FORMAT_CONFIG, env: { GIT_EDITOR: ':', ...pass.env }, title: 'Cloning' }); } finally { pass.release(); }
      return target;
    },
    async init(dir) {
      fs.mkdirSync(String(dir), { recursive: true });
      await proc(String(dir), ['init'], { config: FORMAT_CONFIG }); return api.root(String(dir));
    },

    // ---- history views
    /** Blame of the file (or of `text`, the editor's current content) with full commit messages for hovers. Needs trust: blame runs filters and textconv. */
    async blame(root, file, text = null) {
      const r = rel(root, file);
      await gate(root, 'TextMason is about to run "git blame" here.');
      const out = (await proc(root, ['blame', '--porcelain', ...(text != null ? ['--contents', '-'] : []), '--', r], { config: FORMAT_CONFIG, input: text != null ? String(text) : null })).stdout;
      const lines = parseBlame(out);
      const hashes = [...new Set(lines.map((l) => l.hash))].filter((h) => !/^0+$/.test(h));
      const messages = hashes.length ? parseMessages((await proc(root, ['show', '-s', '-z', '--format=%H%x00%B', ...hashes])).stdout) : {};
      return { lines, messages };
    },
    /** Commit graph: newest first, with lane layout. */
    async graph(root, { max = 400, all = true } = {}) {
      let commits;
      try { commits = parseGraphLog(await run(root, ['log', '-z', '--topo-order', `--max-count=${Math.min(Math.max(1, Number(max) || 400), 5000)}`, `--format=${GRAPH_FORMAT}`, ...(all ? ['--all'] : [])])); }
      catch (e) { if (/does not have any commits/i.test(e.message)) return []; throw e; }
      const rows = layoutGraph(commits);
      return commits.map((c, i) => ({ ...c, ...rows[i] }));
    },
    /** "Run Git Command…": an argument array (no shell) in a trusted repository; never throws for a git failure. */
    async raw(root, args) {
      if (!Array.isArray(args) || !args.length || args.some((a) => typeof a !== 'string' || a.includes('\0'))) throw new Error('Invalid Git command');
      const why = ttyOnlyReason(args); if (why) throw new Error(`[tty] ${why} Run it in the terminal instead.`);
      const refused = rawRefusal(args); if (refused) throw new Error(`[refused] ${refused}`);
      const sub = args.find((a) => !a.startsWith('-'));
      if (await run(root, ['config', '--get', `alias.${sub}`]).then(() => true, () => false)) throw new Error(`[refused] "${sub}" is a Git alias; aliases cannot be run from TextMason.`);
      return write(root, args, { title: `git ${sub}`, allowFail: true });
    },
  };
  const OPS = new Set(Object.keys(api).filter((k) => k !== 'run'));
  /** IPC entry point: only named operations. */
  api.op = (name, ...args) => { if (!OPS.has(name)) throw new Error(`Unknown Git operation: ${String(name).slice(0, 40)}`); return api[name](...args); };
  return api;
}
