// User tools (FR-X01/X02) and the Basic terminal (FR-X04 P1).
import { spawn } from 'node:child_process';
import os from 'node:os';
import fs from 'node:fs';

/** BUG-002: kill the whole process tree (shell + the program it started), not just the shell. */
export function killTree(child) {
  if (!child || !child.pid) return false;
  // ---- debug: on POSIX the group can outlive its leader (a debuggee whose launcher exited), so signal it anyway
  if (process.platform === 'win32' && (child.exitCode !== null || child.killed && child.signalCode)) return false;
  try {
    if (process.platform === 'win32') spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { windowsHide: true, stdio: 'ignore' }).on('error', () => { try { child.kill(); } catch { /* gone */ } });
    else {
      process.kill(-child.pid, 'SIGTERM');
      // interactive shells ignore SIGTERM: escalate if the group is still alive
      setTimeout(() => { try { process.kill(-child.pid, 0); process.kill(-child.pid, 'SIGKILL'); } catch { /* group gone */ } }, 1500).unref();
    }
  } catch { try { child.kill(); } catch { /* already gone */ } }
  return true;
}
const DETACH = process.platform !== 'win32'; // own process group on POSIX so the group can be signalled

export class ToolService {
  constructor(emit) { this.emit = emit; this.procs = new Map(); this.seq = 0; }
  /** Run a command with shell; streams output events. */
  run({ command, cwd, env }) {
    const id = ++this.seq;
    const child = spawn(command, { cwd: cwd && fs.existsSync(cwd) ? cwd : os.homedir(), shell: true, env: { ...process.env, ...(env || {}), FORCE_COLOR: '0' }, windowsHide: true, detached: DETACH });
    this.procs.set(id, child);
    child.stdout.on('data', (d) => this.emit('tool:output', { id, stream: 'stdout', data: d.toString() }));
    child.stderr.on('data', (d) => this.emit('tool:output', { id, stream: 'stderr', data: d.toString() }));
    child.on('error', (e) => this.emit('tool:output', { id, stream: 'stderr', data: e.message + '\n' }));
    child.on('close', (code) => { this.procs.delete(id); this.emit('tool:exit', { id, code }); });
    return id;
  }
  kill(id) { const c = this.procs.get(id); if (c) killTree(c); return !!c; }
  /** Run as text filter: input on stdin, resolve with stdout (FR-X02). */
  filter({ command, cwd, input, timeoutMs = 60000 }) {
    return new Promise((resolve) => {
      const child = spawn(command, { cwd: cwd && fs.existsSync(cwd) ? cwd : os.homedir(), shell: true, windowsHide: true, detached: DETACH });
      let out = '', err = ''; const t = setTimeout(() => killTree(child), timeoutMs);
      child.stdout.on('data', (d) => { out += d; }); child.stderr.on('data', (d) => { err += d; });
      child.on('error', (e) => { err += e.message; });
      child.on('close', (code) => { clearTimeout(t); resolve({ code, stdout: out, stderr: err }); });
      child.stdin.on('error', () => {}); child.stdin.end(input);
    });
  }
}

export class TerminalService {
  constructor(emit, getSettings) { this.emit = emit; this.getSettings = getSettings; this.terms = new Map(); this.seq = 0; }
  defaultShell() {
    const s = this.getSettings();
    if (s['terminal.shell']) return s['terminal.shell'];
    if (process.platform === 'win32') return s['terminal.shell.windows'] || 'cmd.exe';
    if (process.platform === 'darwin') return s['terminal.shell.osx'] || process.env.SHELL || '/bin/zsh';
    return s['terminal.shell.linux'] || process.env.SHELL || '/bin/bash';
  }
  create({ cwd, shell } = {}) {
    const id = ++this.seq; const sh = shell || this.defaultShell();
    const lower = sh.toLowerCase();
    let args = [];
    if (lower.includes('powershell') || lower.includes('pwsh')) args = ['-NoLogo', '-NoExit', '-Command', '-'];
    else if (lower.endsWith('cmd.exe') || lower === 'cmd') args = ['/Q', '/K', 'prompt $P$G$_'];
    else args = ['-i'];
    const child = spawn(sh, args, { cwd: cwd && fs.existsSync(cwd) ? cwd : os.homedir(), env: { ...process.env, TERM: 'dumb', FORCE_COLOR: '0', PS1: '\\w$ ' }, windowsHide: true, detached: DETACH });
    this.terms.set(id, child);
    child.stdout.on('data', (d) => this.emit('term:data', { id, data: d.toString() }));
    child.stderr.on('data', (d) => this.emit('term:data', { id, data: d.toString() }));
    child.on('error', (e) => this.emit('term:data', { id, data: `\n[${e.message}]\n` }));
    child.on('close', (code) => { this.terms.delete(id); this.emit('term:exit', { id, code }); });
    return { id, shell: sh };
  }
  write(id, data) { const c = this.terms.get(id); if (c && c.stdin.writable) c.stdin.write(data); return !!c; }
  kill(id) { const c = this.terms.get(id); if (c) killTree(c); return !!c; }
  dispose() { for (const c of this.terms.values()) killTree(c); }
}

/** "Open in External Terminal" (FR-X04). BUG-007: every spawn has an error handler, so a missing
 * terminal program can never crash the main process; candidates are tried in order. */
export function openExternalTerminal(dir, onResult = () => {}) {
  const cwd = dir && fs.existsSync(dir) ? dir : os.homedir();
  const candidates = process.platform === 'win32'
    ? [['wt.exe', ['-d', cwd]], ['cmd.exe', ['/c', 'start', 'cmd.exe', '/K', `cd /d "${cwd}"`]]]
    : process.platform === 'darwin' ? [['open', ['-a', 'Terminal', cwd]]]
      : [['x-terminal-emulator', []], ['gnome-terminal', []], ['konsole', []], ['xterm', []]];
  const tryAt = (i) => {
    if (i >= candidates.length) return onResult(false);
    const [cmd, args] = candidates[i];
    const child = spawn(cmd, args, { cwd, detached: true, stdio: 'ignore', windowsHide: false });
    child.on('error', () => tryAt(i + 1));
    child.on('spawn', () => { child.unref(); onResult(cmd); });
  };
  tryAt(0);
  return true;
}
