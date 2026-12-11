// Debugger: a Debug Adapter Protocol client in the main process. Starts adapters over stdio or TCP, runs the
// initialize → launch/attach → breakpoints → configurationDone handshake, answers reverse requests and
// forwards events to the renderer on 'debug:event'.
import { spawn } from 'node:child_process';
import { EventEmitter } from 'node:events';
import net from 'node:net';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import { MessageReader, encodeMessage, substituteVariables, adapterFor, launchArguments, formatError, parseLaunchJson, LAUNCH_TEMPLATES } from '../core/dapProtocol.mjs';
import { killTree } from './processes.mjs';
import { getTrust } from './trust.mjs';

const DETACH = process.platform !== 'win32'; // own process group on POSIX so killTree reaches the whole tree

export class DapClient extends EventEmitter {
  constructor({ timeoutMs = 10000 } = {}) {
    super();
    Object.assign(this, { seq: 1, pending: new Map(), timeoutMs, closed: false, out: null });
    this.reverse = async (command) => { throw new Error(`Unsupported request "${command}"`); };
  }
  attach(readable, writable) {
    const reader = new MessageReader((e) => this.emit('protocolError', e));
    readable.on('data', (d) => { for (const m of reader.push(d)) this.dispatch(m); });
    readable.on('close', () => this.close('The debug adapter closed the connection'));
    writable.on('error', () => this.close('Lost the connection to the debug adapter'));
    this.out = writable;
  }
  send(msg) { if (!this.closed) this.out.write(encodeMessage({ seq: this.seq++, ...msg })); }
  request(command, args = {}, { timeoutMs = this.timeoutMs } = {}) {
    if (this.closed) return Promise.reject(new Error(`The debug adapter is not running (${command})`));
    const seq = this.seq;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { this.pending.delete(seq); reject(new Error(`Debug request "${command}" timed out after ${timeoutMs} ms`)); }, timeoutMs);
      this.pending.set(seq, { resolve, reject, timer });
      this.send({ type: 'request', command, arguments: args });
    });
  }
  async dispatch(m) {
    if (m.type === 'response') {
      const p = this.pending.get(m.request_seq); if (!p) return;
      this.pending.delete(m.request_seq); clearTimeout(p.timer);
      if (m.success) p.resolve(m.body && typeof m.body === 'object' ? m.body : {}); else p.reject(new Error(formatError(m)));
    } else if (m.type === 'event' && typeof m.event === 'string') this.emit('event', m.event, m.body && typeof m.body === 'object' ? m.body : {});
    else if (m.type === 'request' && typeof m.command === 'string') {
      let body = null; let error = null;
      try { body = await this.reverse(m.command, m.arguments || {}); } catch (e) { error = e.message; }
      this.send({ type: 'response', request_seq: m.seq, command: m.command, success: !error, ...(error ? { message: error } : { body: body || {} }) });
    }
  }
  close(reason) {
    if (this.closed) return; this.closed = true;
    for (const p of this.pending.values()) { clearTimeout(p.timer); p.reject(new Error(reason)); }
    this.pending.clear();
    try { this.out?.end(); } catch { /* already closed */ }
    this.emit('close', reason);
  }
}

function mergeEnv(extra) {
  const env = { ...process.env };
  for (const [k, v] of Object.entries(extra || {})) { if (v == null) delete env[k]; else env[k] = String(v); }
  return env;
}
function spawnProcess(command, args, { cwd, env, stdio = 'pipe' } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, args, { cwd: cwd && fs.existsSync(cwd) ? cwd : undefined, env: mergeEnv(env), windowsHide: true, detached: DETACH, stdio });
    child.once('error', reject);
    child.once('spawn', () => { child.off('error', reject); child.on('error', () => {}); resolve(child); });
  });
}
async function spawnAdapter(spec, args) {
  let last;
  for (const command of [spec.command, ...(spec.fallbacks || [])]) {
    try { return await spawnProcess(command, args, spec); } catch (e) { last = new Error(`Cannot start debug adapter "${command}": ${e.code === 'ENOENT' ? 'program not found (is it installed and on PATH?)' : e.message}`); }
  }
  throw last;
}
export const freePort = () => new Promise((resolve, reject) => {
  const srv = net.createServer(); srv.once('error', reject);
  srv.listen(0, '127.0.0.1', () => { const { port } = srv.address(); srv.close(() => resolve(port)); });
});
/** Connects, retrying while an adapter server we just started is still coming up. */
export function connectTcp(host, port, timeoutMs, alive = () => false) {
  const t0 = Date.now();
  return new Promise((resolve, reject) => {
    const attempt = () => {
      const sock = net.connect({ host, port });
      sock.once('connect', () => { sock.removeAllListeners('error'); resolve(sock); });
      sock.once('error', (e) => {
        sock.destroy();
        if (alive() && Date.now() - t0 < timeoutMs) setTimeout(attempt, 100);
        else reject(new Error(`Cannot connect to the debug adapter at ${host}:${port}: ${e.message}`));
      });
    };
    attempt();
  });
}

const shQuote = (a) => `'${String(a).replace(/'/g, "'\\''")}'`;
const appleString = (t) => `"${t.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
/** runInTerminal with kind "external": how to open a new OS terminal window running the debuggee.
 * Windows: the program itself is started detached, which gives it its own console window; no cmd.exe parses the
 * command line, so quotes, %VAR% and ^ in arguments stay literal. POSIX: every argument is single-quoted. */
export function externalTerminalCandidates({ args, cwd, env }, platform = process.platform) {
  if (platform === 'win32') return [[args[0], args.slice(1), { windowsHide: false }]];
  const posixEnv = Object.entries(env || {}).map(([k, v]) => (v == null ? `-u ${shQuote(k)}` : shQuote(`${k}=${v}`)));
  const line = (posixEnv.length ? `env ${posixEnv.join(' ')} ` : '') + args.map(shQuote).join(' ');
  const script = `cd ${shQuote(cwd || '.')} && ${line}; echo; echo '[process exited — press Enter]'; read -r _`;
  if (platform === 'darwin') return [['osascript', ['-e', `tell application "Terminal" to do script ${appleString(script)}`, '-e', 'tell application "Terminal" to activate'], {}]];
  return [['x-terminal-emulator', ['-e', 'sh', '-c', script], {}], ['gnome-terminal', ['--', 'sh', '-c', script], {}], ['konsole', ['-e', 'sh', '-c', script], {}], ['xterm', ['-e', 'sh', '-c', script], {}]];
}
function openExternal(req) {
  const list = externalTerminalCandidates(req);
  return new Promise((resolve) => {
    const tryAt = (i) => {
      if (i >= list.length) return resolve(null);
      const [cmd, args, opts] = list[i];
      const child = spawn(cmd, args, { cwd: req.cwd && fs.existsSync(req.cwd) ? req.cwd : undefined, env: mergeEnv(req.env), detached: true, stdio: 'ignore', ...opts });
      child.on('error', () => tryAt(i + 1));
      child.on('spawn', () => { child.unref(); resolve(child); });
    };
    tryAt(0);
  });
}

// Requests the renderer may send through debug:request. Lifecycle requests have their own methods.
const PASS_THROUGH = new Set(['threads', 'stackTrace', 'scopes', 'variables', 'evaluate', 'setVariable', 'setExpression', 'continue', 'next', 'stepIn', 'stepOut', 'stepBack', 'reverseContinue', 'pause', 'source', 'loadedSources', 'exceptionInfo', 'completions', 'restartFrame', 'goto', 'modules']);
const RESUMES = new Set(['continue', 'next', 'stepIn', 'stepOut', 'stepBack', 'reverseContinue', 'restartFrame', 'goto']);
const FORWARDED = new Set(['stopped', 'continued', 'output', 'breakpoint', 'thread', 'terminated', 'exited']);

function withTimeout(promise, ms, what) {
  let timer;
  return Promise.race([promise, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`${what} timed out after ${ms} ms`)), ms); })]).finally(() => clearTimeout(timer));
}
const clean = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined && v !== null && v !== ''));

export class DebugService {
  constructor({ emit, getSettings = () => ({}), terminal = null, trust = { request: async (dir, reason) => getTrust().request(dir, reason) }, timeoutMs = 10000, launchTimeoutMs = 60000, platform = process.platform }) {
    Object.assign(this, { emit, getSettings, terminal, trust, timeoutMs, launchTimeoutMs, platform });
    this.sessions = new Map(); this.seq = 0;
    this.breakpoints = new Map(); this.functionBreakpoints = []; this.exceptionFilters = [];
  }
  info(s) { return { id: s.id, name: s.name, type: s.type, request: s.cfg.request, state: s.state, parent: s.parent ? s.parent.id : null, capabilities: s.capabilities }; }
  list() { return [...this.sessions.values()].map((s) => this.info(s)); }
  notify(s, kind, extra = {}) { this.flushOutput(s); this.emit('debug:event', { session: s.id, kind, ...extra }); }
  setState(s, state) { if (s.state === state || s.state === 'ended') return; s.state = state; this.notify(s, 'session', { info: this.info(s) }); }
  /** Output is batched (16 ms or 64 KB) so a chatty debuggee cannot flood the renderer with IPC messages. */
  output(s, text, category) {
    const o = s.out;
    if (o && o.category !== category) this.flushOutput(s);
    if (!s.out) s.out = { category, text: '', timer: setTimeout(() => this.flushOutput(s), 16) };
    s.out.text += text;
    if (s.out.text.length >= 64 * 1024) this.flushOutput(s);
  }
  flushOutput(s) {
    const o = s.out; if (!o) return; s.out = null; clearTimeout(o.timer);
    this.emit('debug:event', { session: s.id, kind: 'event', event: 'output', body: { category: o.category, output: o.text } });
  }

  async start({ config, folder = '', file = '', breakpoints, functionBreakpoints, exceptionFilters, parent = null }) {
    if (!config || typeof config.type !== 'string') throw new Error('A debug configuration needs a "type"');
    if (breakpoints) this.breakpoints = new Map(Object.entries(breakpoints));
    if (functionBreakpoints) this.functionBreakpoints = functionBreakpoints;
    if (exceptionFilters) this.exceptionFilters = exceptionFilters;
    const cfg = parent ? config : substituteVariables(config, { file, workspaceFolder: folder, env: process.env });
    const spec = parent ? parent.childSpec : adapterFor(cfg, { platform: this.platform, settings: this.getSettings() });
    const s = { id: ++this.seq, name: cfg.name || cfg.type, type: cfg.type, cfg, folder, file, parent, state: 'starting', capabilities: {}, procs: [], children: new Set() };
    parent?.children.add(s);
    this.sessions.set(s.id, s); this.notify(s, 'session', { info: this.info(s) });
    try {
      await this.connect(s, spec);
      await this.handshake(s);
      return this.info(s);
    } catch (e) { await this.stop(s.id); throw e; }
  }

  describeAdapter(config, folder, file) {
    const spec = adapterFor(substituteVariables(config, { file, workspaceFolder: folder, env: process.env }), { platform: this.platform, settings: this.getSettings() });
    return spec.command ? `"${[spec.command, ...spec.args].join(' ')}"` : `at ${spec.host}:${spec.port}`;
  }
  async requireTrust(folder, reason) {
    if (!(await this.trust.request(folder, reason))) throw new Error('Debugging cancelled: the folder is not trusted.');
  }
  /** Starts a configuration from <folder>/.textmason/launch.json. A workspace file can name any program, so the folder must be trusted. */
  async startFromLaunchJson({ folder, name, file = '', ...rest }) {
    let text;
    try { text = await fsp.readFile(path.join(folder, '.textmason', 'launch.json'), 'utf8'); } catch { throw new Error(`There is no .textmason/launch.json in ${folder}`); }
    const config = parseLaunchJson(text).find((c) => c.name === name);
    if (!config) throw new Error(`.textmason/launch.json has no configuration named "${name}"`);
    await this.requireTrust(folder, `Run the debug adapter ${this.describeAdapter(config, folder, file)} from .textmason/launch.json`);
    return this.start({ config, folder, file, ...rest });
  }
  /** Debugs the open file with a built-in preset (no launch.json). Presets that use paths inside the folder still need trust. */
  async startPreset({ preset, folder = '', file = '', ...rest }) {
    const t = LAUNCH_TEMPLATES.find((x) => x.label === preset && !x.config.adapter);
    if (!t) throw new Error(`Unknown debug preset "${preset}"`);
    if (JSON.stringify(t.config).includes('${workspaceFolder}')) await this.requireTrust(folder, `Debug with the "${preset}" preset, which runs programs from this folder`);
    return this.start({ config: t.config, folder, file, ...rest });
  }

  async connect(s, spec) {
    const client = new DapClient({ timeoutMs: this.timeoutMs }); s.client = client;
    let sock = null;
    if (spec.command) {
      const port = spec.port === 0 ? await freePort() : spec.port;
      const args = spec.args.map((a) => (port == null ? a : a.replaceAll('${port}', String(port))));
      const proc = await spawnAdapter(spec, args); s.procs.push(proc);
      proc.stderr.on('data', (d) => this.output(s, String(d), 'stderr'));
      if (port == null) { client.attach(proc.stdout, proc.stdin); s.childSpec = spec; }
      else {
        proc.stdout.on('data', (d) => this.output(s, String(d), 'console'));
        sock = await connectTcp(spec.host || '127.0.0.1', port, this.timeoutMs, () => proc.exitCode === null);
        s.childSpec = { host: spec.host || '127.0.0.1', port };
      }
    } else { sock = await connectTcp(spec.host, spec.port, this.timeoutMs); s.childSpec = spec; }
    if (sock) client.attach(sock, sock);
    client.reverse = (command, args) => this.reverseRequest(s, command, args);
    client.on('event', (ev, body) => this.onEvent(s, ev, body));
    client.on('protocolError', (e) => this.output(s, e.message + '\n', 'stderr'));
    client.on('close', () => this.stop(s.id));
  }

  async handshake(s) {
    const c = s.client;
    const initialized = new Promise((resolve) => { s.onInitialized = resolve; });
    s.capabilities = await c.request('initialize', { clientID: 'textmason', clientName: 'TextMason', adapterID: s.type, locale: 'en', pathFormat: 'path', linesStartAt1: true, columnsStartAt1: true, supportsVariableType: true, supportsRunInTerminalRequest: true, supportsStartDebuggingRequest: true });
    // Some adapters (debugpy) answer launch only after configurationDone, so breakpoints go out once "initialized" arrives.
    const launched = c.request(s.cfg.request === 'attach' ? 'attach' : 'launch', launchArguments(s.cfg), { timeoutMs: this.launchTimeoutMs });
    launched.catch(() => {});
    await withTimeout(Promise.race([initialized, launched.then(() => initialized)]), this.launchTimeoutMs, 'Waiting for the debug adapter to initialize');
    for (const [path, list] of this.breakpoints) await this.sendBreakpoints(s, path, list);
    await this.sendFunctionBreakpoints(s);
    await this.sendExceptionFilters(s);
    s.configured = true;
    if (s.capabilities.supportsConfigurationDoneRequest) await c.request('configurationDone', {});
    await launched;
    if (s.state === 'starting') this.setState(s, 'running');
  }

  async sendBreakpoints(s, path, list) {
    const r = await s.client.request('setBreakpoints', { source: { path, name: path.split(/[\\/]/).pop() }, breakpoints: list.map((b) => clean({ line: b.line, column: b.column, condition: b.condition, hitCondition: b.hitCondition, logMessage: b.logMessage })), sourceModified: false });
    this.notify(s, 'breakpoints', { path, breakpoints: r.breakpoints || [] });
  }
  async sendFunctionBreakpoints(s) {
    if (!s.capabilities.supportsFunctionBreakpoints) return;
    await s.client.request('setFunctionBreakpoints', { breakpoints: this.functionBreakpoints.map((b) => clean({ name: b.name, condition: b.condition, hitCondition: b.hitCondition })) });
  }
  async sendExceptionFilters(s) {
    const known = (s.capabilities.exceptionBreakpointFilters || []).map((f) => f.filter);
    if (known.length) await s.client.request('setExceptionBreakpoints', { filters: this.exceptionFilters.filter((f) => known.includes(f)) });
  }
  configured() { return [...this.sessions.values()].filter((s) => s.configured && s.state !== 'ended'); }
  async eachSession(fn) { const errors = []; for (const s of this.configured()) await fn(s).catch((e) => { errors.push(e.message); this.output(s, e.message + '\n', 'stderr'); }); return errors; }
  async setBreakpoints(path, list) {
    if (list.length) this.breakpoints.set(path, list); else this.breakpoints.delete(path);
    return this.eachSession((s) => this.sendBreakpoints(s, path, list));
  }
  async setFunctionBreakpoints(list) { this.functionBreakpoints = list; return this.eachSession((s) => this.sendFunctionBreakpoints(s)); }
  async setExceptionFilters(list) { this.exceptionFilters = list; return this.eachSession((s) => this.sendExceptionFilters(s)); }

  onEvent(s, event, body) {
    if (event === 'initialized') { s.onInitialized?.(); return; }
    if (!FORWARDED.has(event)) return;
    if (event === 'output') { if (typeof body.output === 'string') this.output(s, body.output, typeof body.category === 'string' ? body.category : 'console'); return; }
    if (event === 'stopped') this.setState(s, 'stopped');
    if (event === 'continued') this.setState(s, 'running');
    this.notify(s, 'event', { event, body });
    if (event === 'terminated') this.stop(s.id);
  }

  async request(id, command, args = {}) {
    const s = this.sessions.get(id); if (!s) throw new Error(`No debug session ${id}`);
    if (!PASS_THROUGH.has(command)) throw new Error(`Debug request "${command}" is not allowed`);
    if (RESUMES.has(command)) this.setState(s, 'running');
    return s.client.request(command, args);
  }

  async restart(id) {
    let s = this.sessions.get(id); if (!s) throw new Error(`No debug session ${id}`);
    while (s.parent) s = s.parent;
    if (s.capabilities.supportsRestartRequest) { await s.client.request('restart', { arguments: launchArguments(s.cfg) }); return this.info(s); }
    await this.stop(s.id);
    return this.start({ config: s.cfg, folder: s.folder, file: s.file });
  }

  async reverseRequest(s, command, args) {
    if (command === 'runInTerminal') return this.runInTerminal(s, args);
    if (command === 'startDebugging') {
      this.start({ config: { ...args.configuration, request: args.request }, parent: s, folder: s.folder, file: s.file }).catch((e) => this.output(s, `Child debug session failed: ${e.message}\n`, 'stderr'));
      return {};
    }
    throw new Error(`Unsupported request "${command}"`);
  }

  async runInTerminal(s, req) {
    if (!Array.isArray(req.args) || !req.args.length) throw new Error('runInTerminal: no command given');
    if (this.terminal) return this.terminal.run(req);
    if (req.kind === 'external') {
      const child = await openExternal(req);
      if (child && process.platform === 'win32') { s.procs.push(child); return { processId: child.pid }; }
      if (child) return {};
    }
    // TextMason's terminal cannot run a given command, so the debuggee runs directly with its output in the Debug Console.
    const child = await spawnProcess(req.args[0], req.args.slice(1), { cwd: req.cwd, env: req.env, stdio: ['ignore', 'pipe', 'pipe'] });
    s.procs.push(child);
    child.stdout.on('data', (d) => this.output(s, String(d), 'stdout'));
    child.stderr.on('data', (d) => this.output(s, String(d), 'stderr'));
    return { processId: child.pid };
  }

  async stop(id) {
    const s = this.sessions.get(id); if (!s || s.stopping) return false;
    s.stopping = true;
    for (const child of [...s.children]) await this.stop(child.id);
    if (s.client && !s.client.closed) {
      await s.client.request('disconnect', { restart: false, terminateDebuggee: s.cfg.request !== 'attach' }, { timeoutMs: 2000 }).catch(() => {});
      s.client.close('Debugging stopped');
    }
    this.ended(s);
    return true;
  }
  ended(s) {
    this.flushOutput(s);
    for (const p of s.procs) killTree(p);
    this.sessions.delete(s.id); s.parent?.children.delete(s);
    this.setState(s, 'ended');
  }
  /** App quit: kill every adapter and debuggee tree right away. */
  dispose() { for (const s of [...this.sessions.values()]) { s.stopping = true; s.client?.close('TextMason is closing'); this.ended(s); } }
}

const sessionId = (v) => { const n = Number(v); if (!Number.isInteger(n) || n <= 0) throw new Error('session id must be a positive integer'); return n; };
const isObject = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
const optStr = (v) => (typeof v === 'string' && v ? v : undefined);
export function breakpointList(list) {
  if (!Array.isArray(list)) throw new Error('breakpoints must be an array');
  return list.map((b) => {
    if (!isObject(b) || !Number.isInteger(b.line) || b.line < 1) throw new Error('each breakpoint needs a positive integer "line"');
    return clean({ line: b.line, column: Number.isInteger(b.column) ? b.column : undefined, condition: optStr(b.condition), hitCondition: optStr(b.hitCondition), logMessage: optStr(b.logMessage) });
  });
}
const nameList = (list) => (Array.isArray(list) ? list.filter((x) => isObject(x) && optStr(x.name)).map((x) => clean({ name: x.name, condition: optStr(x.condition), hitCondition: optStr(x.hitCondition) })) : []);
const stringList = (list) => (Array.isArray(list) ? list.filter((x) => typeof x === 'string') : []);

/** Wires the debug IPC channels. `handle` is main's sender-validating ipc wrapper. */
/** Wires the debug IPC channels. `handle` is main's sender-validating ipc wrapper; `onRendererReset` fires when the
 * renderer crashes or reloads, so sessions it can no longer see are stopped. */
export function registerDebug({ handle, emit, getSettings, onQuit, onRendererReset, trust }) {
  const svc = new DebugService({ emit, getSettings, ...(trust ? { trust } : {}) });
  // The renderer names a launch.json configuration or a built-in preset; it never sends a command line to run.
  handle('debug:start', (opts) => {
    if (!isObject(opts) || !(optStr(opts.name) || optStr(opts.preset))) throw new Error('debug:start needs { name } or { preset }');
    const bps = isObject(opts.breakpoints) ? Object.fromEntries(Object.entries(opts.breakpoints).map(([p, l]) => [p, breakpointList(l)])) : undefined;
    const common = { folder: optStr(opts.folder) || '', file: optStr(opts.file) || '', breakpoints: bps, functionBreakpoints: opts.functionBreakpoints && nameList(opts.functionBreakpoints), exceptionFilters: opts.exceptionFilters && stringList(opts.exceptionFilters) };
    if (opts.name) { if (!common.folder) throw new Error('debug:start with a configuration name needs the workspace folder'); return svc.startFromLaunchJson({ name: opts.name, ...common }); }
    return svc.startPreset({ preset: opts.preset, ...common });
  });
  handle('debug:request', (id, command, args) => svc.request(sessionId(id), String(command), isObject(args) ? args : {}));
  handle('debug:stop', (id) => svc.stop(sessionId(id)));
  handle('debug:restart', (id) => svc.restart(sessionId(id)));
  handle('debug:sessions', () => svc.list());
  handle('debug:setBreakpoints', (path, list) => { if (typeof path !== 'string' || !path) throw new Error('path must be a non-empty string'); return svc.setBreakpoints(path, breakpointList(list)); });
  handle('debug:setFunctionBreakpoints', (list) => svc.setFunctionBreakpoints(nameList(list)));
  handle('debug:setExceptionFilters', (list) => svc.setExceptionFilters(stringList(list)));
  onQuit(() => svc.dispose());
  onRendererReset(() => svc.dispose());
  return svc;
}
