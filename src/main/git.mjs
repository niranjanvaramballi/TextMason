// Git integration service (FR-GIT-001..008). Runs the user's installed `git` with argument arrays (never a shell).
// Repository config that can execute programs is overridden, pathspecs are literal, revisions are validated
// and file paths must resolve inside the repository root.
import { execFile as nodeExecFile } from 'node:child_process';
import path from 'node:path';
import fs from 'node:fs';
import { parseStatusZ, parseLog, parseNameStatusZ, parseBranches, isSafeRev, LOG_FORMAT, BRANCH_FORMAT } from '../core/gitParse.mjs';
import { decode } from '../core/encoding.mjs';

// A cloned repository's .git/config must not be able to run programs when TextMason reads status.
const SAFE_CONFIG = ['-c', 'core.quotepath=off', '-c', 'color.ui=false', '-c', 'core.fsmonitor=false', '-c', `core.hooksPath=${process.platform === 'win32' ? 'NUL' : '/dev/null'}`,
  '-c', 'protocol.ext.allow=never', '-c', 'core.sshCommand=', '-c', 'diff.external=', '-c', 'core.pager=cat'];
const MAX_SHOW = 32 * 1024 * 1024;

export function createGit({ execFile = nodeExecFile, bin = 'git' } = {}) {
  const run = (cwd, args, { buffer = false } = {}) => new Promise((resolve, reject) => {
    execFile(bin, [...SAFE_CONFIG, ...args], { cwd, maxBuffer: 64 * 1024 * 1024, windowsHide: true, encoding: buffer ? 'buffer' : 'utf8', env: { ...process.env, GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0', GIT_LITERAL_PATHSPECS: '1' } }, (err, stdout, stderr) => {
      if (err) { const e = new Error(String(stderr || err.message).trim().split('\n')[0] || 'git failed'); e.code = err.code; return reject(e); }
      resolve(stdout);
    });
  });
  const rev = (r) => { if (!isSafeRev(r)) throw new Error(`Invalid revision: ${String(r).slice(0, 40)}`); return r; };
  const real = (p) => { try { return fs.realpathSync.native(p); } catch { return path.resolve(p); } };
  const rel = (root, p) => {
    const abs = path.resolve(root, String(p));
    const r = path.relative(real(root), path.join(real(path.dirname(abs)), path.basename(abs)));
    if (!r || r === '..' || r.startsWith('..' + path.sep) || path.isAbsolute(r)) throw new Error('Path is outside the repository');
    return r.split(path.sep).join('/');
  };
  const stageNo = (n) => { const k = Number(n); if (![0, 1, 2, 3].includes(k) || n === '' || n === true) throw new Error(`Invalid merge stage: ${n}`); return k; };
  return {
    run,
    /** Repository top-level for a folder or file, or null when not in a repository / git missing. */
    async root(p) {
      let dir = p; try { if (!fs.statSync(p).isDirectory()) dir = path.dirname(p); } catch { return null; }
      try { return path.resolve((await run(dir, ['rev-parse', '--show-toplevel'])).trim()); } catch { return null; }
    },
    async status(root) {
      const branchOf = () => run(root, ['symbolic-ref', '--short', '-q', 'HEAD']).catch(() => run(root, ['rev-parse', '--short', 'HEAD']).then((h) => `(detached ${h.trim()})`)).catch(() => '(no branch)');
      const [out, branch] = await Promise.all([run(root, ['status', '--porcelain=v1', '-z', '-unormal']), branchOf()]);
      return { branch: branch.trim(), files: parseStatusZ(out) };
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
      const args = ['log', `--max-count=${Math.min(Math.max(1, Number(max) || 200), 5000)}`, `--format=${LOG_FORMAT}`];
      if (file) args.push('--follow', '--', rel(root, file));
      try { return parseLog(await run(root, args)); } catch (e) { if (/does not have any commits/i.test(e.message)) return []; throw e; }
    },
    async branches(root) { return parseBranches(await run(root, ['branch', '-a', `--format=${BRANCH_FORMAT}`])); },
    async diffNames(root, a, b) { return parseNameStatusZ(await run(root, ['diff', '--name-status', '-z', '-M', rev(a), rev(b), '--'])); },
    async stage(root, files) { const list = (files || []).map((f) => rel(root, f)); if (list.length) await run(root, ['add', '--', ...list]); return true; },
    async unstage(root, files) {
      const list = (files || []).map((f) => rel(root, f)); if (!list.length) return true;
      const hasHead = await run(root, ['rev-parse', '--verify', '-q', 'HEAD']).then(() => true, () => false);
      await run(root, hasHead ? ['restore', '--staged', '--', ...list] : ['rm', '--cached', '-q', '--', ...list]); // no commits yet: nothing to restore from
      return true;
    },
  };
}
