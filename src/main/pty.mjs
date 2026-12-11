// Integrated terminal (FR-X04): real pseudo-terminals through node-pty, streamed to xterm.js in the renderer.
import { createRequire } from 'node:module';
import { execFile, execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const require = createRequire(import.meta.url);

/** node-pty is loaded from app.asar.unpacked so spawn-helper, conpty.dll and its worker script are real files. */
export function loadNodePty(platform = process.platform) {
  const entry = require.resolve('node-pty').replace(/([\\/])app\.asar([\\/])/, '$1app.asar.unpacked$2');
  if (platform === 'darwin') ensureExecutable(path.join(path.dirname(entry), '..', 'prebuilds', `darwin-${process.arch}`, 'spawn-helper'));
  return require(entry);
}

/** The npm tarball of node-pty 1.1.0 ships spawn-helper without the execute bit; without it every spawn fails on macOS. */
export function ensureExecutable(file) {
  try { const { mode } = fs.statSync(file); if (!(mode & 0o111)) fs.chmodSync(file, mode | 0o755); return true; } catch { return false; }
}

function findOnPath(name, env, exists) {
  const dirs = (env.PATH || env.Path || '').split(';').filter(Boolean);
  for (const d of dirs) { const p = path.win32.join(d, name); if (exists(p)) return p; }
  return null;
}

/** Shells available on this machine, default first. Each: { id, name, path, args }. */
export function detectShells({ platform = process.platform, env = process.env, exists = fs.existsSync, readFile = (f) => fs.readFileSync(f, 'utf8') } = {}) {
  if (platform === 'win32') {
    const sys = env.SystemRoot || env.windir || 'C:\\Windows';
    const pf = [env.ProgramFiles, env.ProgramW6432, env['ProgramFiles(x86)']].filter(Boolean);
    const first = (list) => list.find((p) => p && exists(p)) || null;
    const pwsh = findOnPath('pwsh.exe', env, exists) || first(pf.map((d) => path.win32.join(d, 'PowerShell', '7', 'pwsh.exe')));
    const winPs = path.win32.join(sys, 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
    const gitBash = first([...pf.map((d) => path.win32.join(d, 'Git', 'bin', 'bash.exe')), env.LOCALAPPDATA && path.win32.join(env.LOCALAPPDATA, 'Programs', 'Git', 'bin', 'bash.exe')]);
    return [
      pwsh && { id: 'pwsh', name: 'PowerShell', path: pwsh, args: ['-NoLogo'] },
      { id: 'powershell', name: 'Windows PowerShell', path: winPs, args: ['-NoLogo'] },
      { id: 'cmd', name: 'Command Prompt', path: env.ComSpec || path.win32.join(sys, 'System32', 'cmd.exe'), args: [] },
      gitBash && { id: 'gitbash', name: 'Git Bash', path: gitBash, args: ['--login', '-i'] },
    ].filter(Boolean);
  }
  const def = env.SHELL || (platform === 'darwin' ? '/bin/zsh' : '/bin/bash');
  let listed = [];
  try { listed = readFile('/etc/shells').split('\n').map((l) => l.trim()).filter((l) => l.startsWith('/') && !/(nologin|false)$/.test(l)); } catch { /* no /etc/shells */ }
  const seen = new Set(); const out = [];
  for (const p of [def, ...listed]) {
    const name = path.posix.basename(p);
    if (seen.has(name) || (p !== def && !exists(p))) continue;
    seen.add(name); out.push({ id: name, name, path: p, args: platform === 'darwin' ? ['-l'] : [] });
  }
  return out;
}

export function buildEnv(base, extra, platform) {
  const env = { ...base };
  delete env.ELECTRON_RUN_AS_NODE; delete env.ELECTRON_NO_ATTACH_CONSOLE;
  for (const [k, v] of Object.entries(extra && typeof extra === 'object' ? extra : {})) { if (v === null) delete env[k]; else if (typeof v === 'string') env[k] = v; }
  env.TERM_PROGRAM = 'TextMason'; env.COLORTERM = 'truecolor';
  if (platform !== 'win32') { env.TERM = 'xterm-256color'; if (!env.LANG) env.LANG = 'en_US.UTF-8'; }
  return env;
}

const isDir = (p) => { try { return fs.statSync(p).isDirectory(); } catch { return false; } };
/** Explicit cwd, else `terminal.cwd` (absolute, or relative to the workspace folder), else the workspace folder, else home. */
export function resolveCwd({ cwd, folder, setting, home = os.homedir() }) {
  const fromSetting = setting ? (path.isAbsolute(setting) ? setting : folder && path.join(folder, setting)) : null;
  return [cwd, fromSetting, folder].find((p) => p && isDir(p)) || home;
}

/** Process ids of every descendant of `pid` (POSIX), deepest last. */
export function descendants(pid, psOutput) {
  const kids = new Map();
  for (const line of psOutput.split('\n')) { const [c, p] = line.trim().split(/\s+/).map(Number); if (c && p) { if (!kids.has(p)) kids.set(p, []); kids.get(p).push(c); } }
  const out = []; const stack = [pid];
  while (stack.length) for (const c of kids.get(stack.pop()) || []) { out.push(c); stack.push(c); }
  return out;
}

/** Kill a shell and everything it started. POSIX: SIGHUP (what closing a terminal sends), SIGKILL after a grace period or at once when `force`. */
export function killProcessTree(pid, { platform = process.platform, force = false, run = spawn, ps = () => execFileSync('ps', ['-A', '-o', 'pid=,ppid='], { encoding: 'utf8' }), signal = process.kill, done = () => {} } = {}) {
  if (platform === 'win32') {
    const child = run('taskkill', ['/pid', String(pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' });
    child.on('error', done); child.on('exit', () => done());
    return;
  }
  let pids = [pid];
  try { pids = [pid, ...descendants(pid, ps())]; } catch { /* ps unavailable: the shell alone */ }
  const send = (sig) => { for (const p of pids) { try { signal(p, sig); } catch { /* already gone */ } } };
  if (force) send('SIGKILL');
  else { send('SIGHUP'); setTimeout(() => send('SIGKILL'), 1500).unref(); }
  done();
}

/** Current working folder of a process (the shell after `cd`), or null where the OS offers no cheap way to ask. */
export function processCwd(pid, { platform = process.platform, readlink = fs.promises.readlink, run = execFile } = {}) {
  if (platform === 'linux') return readlink(`/proc/${pid}/cwd`).catch(() => null);
  if (platform !== 'darwin') return Promise.resolve(null);
  return new Promise((resolve) => run('lsof', ['-a', '-p', String(pid), '-d', 'cwd', '-Fn'], { timeout: 2000 }, (err, out) => resolve(err ? null : String(out).split('\n').find((l) => l.startsWith('n'))?.slice(1) || null)));
}

const MAX_WRITE = 1 << 20;
const int = (v, name, min, max) => { if (!Number.isInteger(v) || v < min || v > max) throw new Error(`${name} must be an integer in ${min}..${max}`); return v; };
const optStr = (v, name) => { if (v != null && typeof v !== 'string') throw new Error(`${name} must be a string`); return v || null; };

export class PtyService {
  constructor({ emit, getSettings, loader = loadNodePty, platform = process.platform, env = process.env, shells = detectShells, killer = killProcessTree, cwdOf = processCwd, batchMs = 5, maxBatch = 64 * 1024, highWater = 256 * 1024, lowWater = 32 * 1024 }) {
    Object.assign(this, { emit, getSettings, platform, env, detect: shells, killer, cwdOf, batchMs, maxBatch, highWater, lowWater });
    this.terms = new Map(); this.seq = 0;
    try { this.pty = loader(); this.error = null; } catch (e) { this.pty = null; this.error = String(e && e.message || e).split('\n')[0]; }
  }
  get available() { return !!this.pty; }

  /** Shell list with the `terminal.shell` / `terminal.shellArgs` settings applied to the default entry. */
  shells() {
    const s = this.getSettings(); const list = this.detect({ platform: this.platform, env: this.env });
    const custom = typeof s['terminal.shell'] === 'string' && s['terminal.shell'].trim();
    if (custom) list.unshift({ id: 'custom', name: custom.split(/[\\/]/).pop().replace(/\.exe$/i, ''), path: custom, args: [] });
    const args = s['terminal.shellArgs'];
    if (list.length && Array.isArray(args) && args.length && args.every((a) => typeof a === 'string')) list[0] = { ...list[0], args };
    return list;
  }
  info() { return { available: this.available, error: this.error, shells: this.shells().map(({ id, name, path: p }) => ({ id, name, path: p })) }; }

  create(opts = {}) {
    if (!this.pty) throw new Error('Terminal backend unavailable: ' + this.error);
    if (!opts || typeof opts !== 'object' || Array.isArray(opts)) throw new Error('options must be an object');
    const shellId = optStr(opts.shellId, 'shellId'); const list = this.shells();
    const sh = shellId ? list.find((x) => x.id === shellId) : list[0];
    if (!sh) throw new Error('unknown shell ' + shellId);
    const cols = int(opts.cols ?? 80, 'cols', 1, 1000); const rows = int(opts.rows ?? 24, 'rows', 1, 1000);
    const s = this.getSettings();
    const cwd = resolveCwd({ cwd: optStr(opts.cwd, 'cwd'), folder: optStr(opts.folder, 'folder'), setting: typeof s['terminal.cwd'] === 'string' ? s['terminal.cwd'] : '' });
    const spawnOpts = { name: 'xterm-256color', cols, rows, cwd, env: buildEnv(this.env, s['terminal.env'], this.platform) };
    // Windows: the bundled conpty.dll avoids node-pty's fork()-based kill path, which cannot work with the RunAsNode fuse off.
    let proc;
    try { proc = this.pty.spawn(sh.path, sh.args, { ...spawnOpts, useConptyDll: this.platform === 'win32' }); } catch (e) { if (this.platform !== 'win32') throw e; proc = this.pty.spawn(sh.path, sh.args, spawnOpts); }
    const id = ++this.seq;
    const t = { proc, cwd, buf: '', timer: null, unacked: 0, paused: false };
    this.terms.set(id, t);
    proc.onData((d) => this.#data(id, t, d));
    proc.onExit(({ exitCode, signal }) => { this.#flush(id, t); this.terms.delete(id); this.emit('pty:exit', { id, code: exitCode, signal: signal || 0 }); });
    return { id, pid: proc.pid, shell: sh.name, shellId: sh.id, cwd };
  }
  #data(id, t, d) {
    t.buf += d; t.unacked += d.length;
    if (t.buf.length >= this.maxBatch) this.#flush(id, t);
    else if (!t.timer) t.timer = setTimeout(() => this.#flush(id, t), this.batchMs);
    if (!t.paused && t.unacked > this.highWater) { t.paused = true; t.proc.pause(); }
  }
  #flush(id, t) {
    clearTimeout(t.timer); t.timer = null;
    if (t.buf) { const data = t.buf; t.buf = ''; this.emit('pty:data', { id, data }); }
  }
  // Unknown ids return false: the renderer may still write or resize while an exit event is in flight.
  write(id, data) {
    if (typeof data !== 'string' || data.length > MAX_WRITE) throw new Error('data must be a string up to 1 MB');
    const t = this.terms.get(id); if (!t) return false; t.proc.write(data); return true;
  }
  resize(id, cols, rows) {
    int(cols, 'cols', 1, 1000); int(rows, 'rows', 1, 1000);
    const t = this.terms.get(id); if (!t) return false; t.proc.resize(cols, rows); return true;
  }
  /** Renderer reports how many characters xterm has processed; output is paused while too much is in flight. */
  ack(id, chars) {
    const t = this.terms.get(id); if (!t) return false;
    t.unacked = Math.max(0, t.unacked - int(chars, 'chars', 0, Number.MAX_SAFE_INTEGER));
    if (t.paused && t.unacked < this.lowWater) { t.paused = false; t.proc.resume(); }
    return true;
  }
  /** The shell's working folder now (it may have run `cd`); the start folder when the OS cannot tell. */
  async cwd(id) {
    const t = this.terms.get(id); if (!t) return null;
    return (await this.cwdOf(t.proc.pid, { platform: this.platform })) || t.cwd;
  }
  kill(id, { force = false } = {}) {
    const t = this.terms.get(id); if (!t) return false;
    this.killer(t.proc.pid, { platform: this.platform, force, done: () => { try { t.proc.kill(); } catch { /* exited */ } } });
    return true;
  }
  /** Kill every PTY (and run `also`) when the owning page goes away: renderer crash, reload or main-frame navigation. */
  watchOwner(wc, isOwner, also = () => {}) {
    const drop = () => { if (isOwner()) { this.dispose(); also(); } };
    wc.on('render-process-gone', drop);
    // Electron 45 passes one details event; older versions pass (event, url, isInPlace, isMainFrame).
    wc.on('did-start-navigation', (e, _url, inPlace, mainFrame) => { if ((e?.isMainFrame ?? mainFrame) && !(e?.isSameDocument ?? inPlace)) drop(); });
  }
  dispose() { for (const id of [...this.terms.keys()]) this.kill(id, { force: true }); }
}
