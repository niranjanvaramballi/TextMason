// Finds the Git executable. Desktop apps often start with a PATH that does not include Git: macOS apps opened
// from Finder get /usr/bin:/bin:/usr/sbin:/sbin only, and on Windows Git for Windows can be installed without
// adding itself to PATH, or after TextMason started. So besides PATH this checks the standard install folders.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFile as nodeExecFile } from 'node:child_process';

const isFile = (p) => { try { return fs.statSync(p).isFile(); } catch { return false; } };
const listDir = (d) => { try { return fs.readdirSync(d); } catch { return []; } };
/** The environment's PATH entry, whatever its case on Windows ("Path"). */
export const pathKey = (env) => Object.keys(env).find((k) => k.toUpperCase() === 'PATH') || 'PATH';

/** Install folders to check after PATH, most likely first. */
export function gitCandidates({ platform = process.platform, env = process.env, home = os.homedir(), readdir = listDir } = {}) {
  if (platform === 'win32') {
    const P = path.win32; const out = [];
    const roots = [...new Set([env.ProgramW6432, env.ProgramFiles, env['ProgramFiles(x86)'], 'C:\\Program Files'].filter(Boolean))];
    for (const r of roots) out.push(P.join(r, 'Git', 'cmd', 'git.exe'), P.join(r, 'Git', 'bin', 'git.exe'));
    const local = env.LOCALAPPDATA || P.join(home, 'AppData', 'Local');
    out.push(P.join(local, 'Programs', 'Git', 'cmd', 'git.exe'), P.join(env.USERPROFILE || home, 'scoop', 'apps', 'git', 'current', 'cmd', 'git.exe'));
    // GitHub Desktop's own copy of Git, newest version folder first
    const desk = P.join(local, 'GitHubDesktop');
    for (const d of readdir(desk).filter((n) => /^app-\d/.test(n)).sort(byVersion).reverse()) out.push(P.join(desk, d, 'resources', 'app', 'git', 'cmd', 'git.exe'));
    return out;
  }
  if (platform === 'darwin') {
    // /usr/bin/git is only a stub until the Command Line Tools are installed, so the real binaries come first
    return ['/opt/homebrew/bin/git', '/usr/local/bin/git', '/Library/Developer/CommandLineTools/usr/bin/git', '/Applications/Xcode.app/Contents/Developer/usr/bin/git', '/opt/local/bin/git'];
  }
  return ['/usr/bin/git', '/usr/local/bin/git', '/bin/git'];
}

const byVersion = (a, b) => {
  const pa = a.replace(/^app-/, '').split('.').map(Number); const pb = b.replace(/^app-/, '').split('.').map(Number);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) { const d = (pa[i] || 0) - (pb[i] || 0); if (d) return d; }
  return 0;
};

/**
 * The Git executable to use: {path, source} with source 'setting' | 'path' | 'install', or null.
 * setting: the user's git.path; it wins when it names an existing file.
 */
export function locateGit({ platform = process.platform, env = process.env, setting = '', exists = isFile, home = os.homedir(), readdir = listDir } = {}) {
  const win = platform === 'win32'; const P = win ? path.win32 : path.posix;
  const s = String(setting || '').trim().replace(/^"(.*)"$/, '$1');
  if (s && P.isAbsolute(s) && exists(s)) return { path: s, source: 'setting' };
  const names = win ? ['git.exe'] : ['git'];
  for (const d of (env[pathKey(env)] || '').split(win ? ';' : ':')) {
    if (!d || !P.isAbsolute(d)) continue; // a relative PATH entry would make the result depend on the current folder
    if (!win && d === '/usr/bin' && platform === 'darwin') continue; // the stub; the real one is a candidate below
    for (const n of names) { const p = P.join(d, n); if (exists(p)) return { path: p, source: 'path' }; }
  }
  for (const p of gitCandidates({ platform, env, home, readdir })) if (exists(p)) return { path: p, source: 'install' };
  if (platform === 'darwin' && exists('/usr/bin/git')) return { path: '/usr/bin/git', source: 'path' };
  return null;
}

/** What to tell the user when Git cannot be found or run. */
export function gitInstallHint(platform = process.platform) {
  if (platform === 'win32') return 'Install Git for Windows from https://git-scm.com/download/win (or run: winget install --id Git.Git -e --source winget), or choose git.exe with "Git: Locate Git Executable…".';
  if (platform === 'darwin') return 'Install Git with the Command Line Tools (run: xcode-select --install) or Homebrew (brew install git), or choose it with "Git: Locate Git Executable…".';
  return 'Install Git with your package manager (for example: sudo apt install git), or choose it with "Git: Locate Git Executable…".';
}

/** `git --version` of an executable: resolves "git version 2.47.1" etc., rejects when it does not run. */
export function gitVersion(bin, { execFile = nodeExecFile, timeout = 15000 } = {}) {
  return new Promise((resolve, reject) => {
    execFile(bin, ['--version'], { windowsHide: true, timeout }, (err, stdout, stderr) => {
      const out = String(stdout || '').trim();
      if (err || !/^git version /.test(out)) {
        const why = String(stderr || '').trim() || (err && err.message) || out || 'no output';
        // macOS stub without the Command Line Tools
        return reject(new Error(/xcrun|developer path|CommandLineTools/i.test(why) ? 'The Command Line Tools that contain Git are not installed (run: xcode-select --install)' : `Cannot run ${bin}: ${why.split('\n')[0]}`));
      }
      resolve(out);
    });
  });
}

/**
 * Keeps the resolved Git executable. resolve() returns the path or null; invalidate() makes the next call look
 * again (after a settings change, or when the executable disappeared). The folder of a Git found outside PATH is
 * added to process.env PATH so the terminal, user tools and language servers find it too.
 */
export function createGitLocator({ getSetting = () => '', platform = process.platform, env = process.env, locate = locateGit } = {}) {
  let cached; // undefined = not looked yet
  return {
    resolve() {
      if (cached === undefined) {
        const hit = locate({ platform, env, setting: getSetting() });
        cached = hit || null;
        if (hit && hit.source !== 'path') {
          const k = pathKey(env); const sep = platform === 'win32' ? ';' : ':'; const dir = (platform === 'win32' ? path.win32 : path.posix).dirname(hit.path);
          const parts = (env[k] || '').split(sep);
          if (!parts.some((p) => (platform === 'win32' ? p.toLowerCase() === dir.toLowerCase() : p === dir))) env[k] = [env[k], dir].filter(Boolean).join(sep);
        }
      }
      return cached ? cached.path : null;
    },
    info() { this.resolve(); return cached ? { ...cached } : null; },
    invalidate() { cached = undefined; },
  };
}
