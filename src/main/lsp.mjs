// Language Server Protocol client (main process): one server process per (server config, workspace root),
// JSON-RPC 2.0 over stdio, document sync, restart on crash and IPC for the renderer bridge (features/lsp.mjs).
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { killTree } from './processes.mjs';
import { MessageReader, encodeMessage, pathToUri, uriToPath, applyContentChanges, workspaceEditEntries, serverConfigs, lspLanguageId, CLIENT_CAPABILITIES } from '../core/lspProtocol.mjs';
import { getTrust } from './trust.mjs';

const LOG_LEVELS = ['error', 'info', 'messages', 'verbose'];
const MAX_RESTARTS = 3;
export const REQUEST_METHODS = new Set([
  'textDocument/completion', 'completionItem/resolve', 'textDocument/hover', 'textDocument/signatureHelp',
  'textDocument/definition', 'textDocument/declaration', 'textDocument/typeDefinition', 'textDocument/implementation',
  'textDocument/references', 'textDocument/documentHighlight', 'textDocument/documentSymbol', 'textDocument/prepareRename', 'textDocument/rename',
  'textDocument/formatting', 'textDocument/rangeFormatting', 'textDocument/codeAction', 'codeAction/resolve', 'workspace/executeCommand',
]);

/** An executable file: on POSIX the execute bit must be set (Windows decides by extension). */
const isExecutable = (platform) => (p) => {
  try { if (!fs.statSync(p).isFile()) return false; if (platform !== 'win32') fs.accessSync(p, fs.constants.X_OK); return true; } catch { return false; }
};
/** The environment's PATH entry, whatever its case on Windows ("Path"). */
export const pathKey = (env) => Object.keys(env).find((k) => k.toUpperCase() === 'PATH') || 'PATH';
/** Directories GUI apps often miss on PATH (macOS apps started from Finder get a minimal PATH). */
const extraDirs = (home) => ['/usr/local/bin', '/opt/homebrew/bin', '/usr/bin', ...['.local/bin', '.npm-global/bin', '.cargo/bin', 'go/bin', '.dotnet/tools'].map((d) => path.posix.join(home, d))];

/** Resolve a command to an executable file, like `which` / `where`. Relative PATH entries are ignored. */
export function which(cmd, { platform = process.platform, env = process.env, exists = isExecutable(platform) } = {}) {
  const win = platform === 'win32'; const P = win ? path.win32 : path.posix;
  const exts = win ? (env.PATHEXT || '.COM;.EXE;.BAT;.CMD').split(';').filter(Boolean) : [''];
  const variants = (base) => (win && exts.some((e) => e.toUpperCase() === P.extname(base).toUpperCase()) ? [base] : exts.map((e) => base + e));
  if (/[\\/]/.test(cmd)) return P.isAbsolute(cmd) ? variants(cmd).find(exists) || null : null;
  const dirs = (env[pathKey(env)] || '').split(win ? ';' : ':').filter((d) => d && P.isAbsolute(d));
  if (!win) dirs.push(...extraDirs(env.HOME || os.homedir()));
  for (const d of dirs) { const hit = variants(P.join(d, cmd)).find(exists); if (hit) return hit; }
  return null;
}

/**
 * Spawn arguments for a resolved executable. Windows npm shims (.cmd) are run as `node <script>` when the shim's
 * target can be read, which avoids cmd.exe; otherwise cmd.exe runs the shim and arguments that cmd.exe cannot
 * quote safely (% " and line breaks, see "BatBadBut") are refused.
 */
export function spawnSpec(file, args, platform = process.platform, { read = (f) => fs.readFileSync(f, 'utf8'), exists = isExecutable(platform), node = () => which('node', { platform }) } = {}) {
  if (platform !== 'win32' || !/\.(cmd|bat)$/i.test(file)) return { command: file, args, shell: false };
  const W = path.win32; const dir = W.dirname(file);
  let script = null; try { script = /"%~?dp0%\\?([^"%]+\.[cm]?js)"/i.exec(read(file))?.[1]; } catch { /* not readable: use cmd.exe */ }
  const nodeExe = exists(W.join(dir, 'node.exe')) ? W.join(dir, 'node.exe') : node();
  if (script && nodeExe && exists(W.join(dir, script))) return { command: nodeExe, args: [W.join(dir, script), ...args], shell: false };
  if (args.some((a) => /["%\r\n]/.test(a))) throw new Error(`Argument cannot be passed safely to ${W.basename(file)}`);
  const q = (s) => (/[\s&|<>^()]/.test(s) ? `"${s}"` : s);
  return { command: q(file), args: args.map(q), shell: true };
}

/** Nearest folder (walking up from the file) that contains one of the root patterns; never above the open folder. */
export function findRoot(file, patterns, folder, { exists = fs.existsSync, P = path } = {}) {
  const inside = folder && (P.relative(folder, file).split(/[\\/]/)[0] !== '..') && !P.isAbsolute(P.relative(folder, file));
  let dir = P.dirname(file);
  for (;;) {
    if (patterns.some((p) => exists(P.join(dir, p)))) return dir;
    const up = P.dirname(dir);
    if (up === dir || (inside && P.relative(folder, dir) === '')) break;
    dir = up;
  }
  return inside ? folder : P.dirname(file);
}

/** Real path with symlinks resolved; for a path that does not exist yet, its nearest existing ancestor is resolved. */
export function realPath(p) {
  try { return fs.realpathSync.native(p); } catch {
    const up = path.dirname(p); return up === p ? p : path.join(realPath(up), path.basename(p));
  }
}

const TSSERVER = path.join('node_modules', 'typescript', 'lib', 'tsserver.js');
/** TypeScript 5's tsserver.js installed globally next to typescript-language-server, if any. */
export function globalTsserver(resolved, exists = fs.existsSync) {
  const bin = path.dirname(resolved);
  return [path.join(bin, TSSERVER), path.join(bin, '..', 'lib', TSSERVER)].find((p) => exists(p)) || null;
}
/** A workspace's own tsserver.js (root or a parent folder). */
export function workspaceTsserver(root, exists = fs.existsSync) {
  for (let dir = root; ; dir = path.dirname(dir)) { if (exists(path.join(dir, TSSERVER))) return path.join(dir, TSSERVER); if (path.dirname(dir) === dir) return null; }
}

const lookup = (obj, section) => (section ? section.split('.').reduce((o, k) => (o && typeof o === 'object' ? o[k] : undefined), obj) : obj);

export class LspServer {
  constructor(config, root, host) {
    Object.assign(this, { config, root, host, key: `${config.id}\u0000${root}`, state: 'stopped', capabilities: null, registrations: new Map(), docs: new Map(), pending: new Map(), seq: 0, restarts: 0, child: null, stopping: false });
  }
  get name() { return this.config.id; }
  info() { return { key: this.key, name: this.name, root: this.root, state: this.state, languages: this.config.languages, capabilities: this.capabilities, registrations: [...new Set(this.registrations.values())], restarts: this.restarts }; }
  setState(state, detail) { this.state = state; this.host.onState(this, detail); }

  start() {
    this.stopping = false; this.capabilities = null; this.registrations.clear();
    let spec;
    try { spec = spawnSpec(this.config.resolved, this.config.args || [], this.host.platform); } catch (e) { return this.fail(e); }
    const pk = pathKey(this.host.env);
    const env = { ...this.host.env, [pk]: [path.dirname(this.config.resolved), this.host.env[pk] || ''].join(path.delimiter) };
    this.host.log(this, 'info', `Starting ${this.config.resolved} ${(this.config.args || []).join(' ')} in ${this.root}`);
    this.setState('starting');
    const child = spawn(spec.command, spec.args, { cwd: this.root, env, shell: spec.shell, windowsHide: true, detached: this.host.platform !== 'win32', stdio: ['pipe', 'pipe', 'pipe'] });
    this.child = child;
    const reader = new MessageReader((m) => this.onMessage(m), (e) => { this.host.log(this, 'error', `Bad message: ${e.message}`); if (e.fatal && child === this.child) { this.stopping = true; this.setState('error', e.message); killTree(child); } });
    child.stdout.on('data', (d) => reader.feed(d));
    child.stderr.on('data', (d) => this.host.log(this, 'info', `[stderr] ${String(d).trimEnd()}`));
    child.stdin.on('error', () => {}); // server died while we were writing: 'exit' handles it
    child.on('error', (e) => { this.host.log(this, 'error', `Cannot start: ${e.message}`); this.onExit(child, null); });
    child.on('exit', (code, signal) => this.onExit(child, code, signal));
    this.ready = this.initialize();
    this.ready.catch((e) => { // a server that refuses to initialize will not get better by restarting
      if (child !== this.child) return;
      this.host.log(this, 'error', `Initialize failed: ${e.message}`);
      this.stopping = true; this.setState('error', e.message); killTree(child);
    });
    return this.ready;
  }
  fail(e) {
    this.host.log(this, 'error', `Cannot start: ${e.message}`);
    this.stopping = true; this.setState('error', e.message);
    this.ready = Promise.reject(e); this.ready.catch(() => {});
    return this.ready;
  }
  async initialize() {
    const folder = { uri: pathToUri(this.root), name: path.basename(this.root) || this.root };
    const res = await this.request('initialize', {
      processId: process.pid, clientInfo: { name: 'TextMason' }, locale: 'en', rootUri: folder.uri, rootPath: this.root, workspaceFolders: [folder],
      capabilities: CLIENT_CAPABILITIES, initializationOptions: this.config.initializationOptions, trace: 'off',
    }, { timeout: this.host.startTimeoutMs });
    this.capabilities = res?.capabilities || {};
    this.notify('initialized', {});
    if (this.config.settings) this.notify('workspace/didChangeConfiguration', { settings: this.config.settings });
    this.setState('ready');
    for (const d of this.docs.values()) { this.notify('textDocument/didOpen', { textDocument: { uri: d.uri, languageId: d.languageId, version: d.version, text: d.text } }); this.pull(d); }
  }
  onExit(child, code, signal) {
    if (child !== this.child) return;
    this.child = null;
    for (const p of this.pending.values()) { clearTimeout(p.timer); p.reject(new Error('Language server exited')); }
    this.pending.clear();
    if (this.stopping) { if (this.state !== 'error') this.setState('stopped'); return; }
    this.host.log(this, 'error', `Exited unexpectedly (code ${code}${signal ? `, ${signal}` : ''})`);
    if (this.restarts >= MAX_RESTARTS) { this.setState('error', `stopped after ${MAX_RESTARTS} restarts`); return; }
    const delay = this.host.backoffMs * 2 ** this.restarts++;
    this.setState('error', `restarting in ${delay} ms`);
    this.restartTimer = setTimeout(() => this.start(), delay);
  }
  async stop() {
    this.stopping = true; clearTimeout(this.restartTimer);
    const child = this.child; if (!child) { if (this.state !== 'stopped') this.setState('stopped'); return; }
    const exited = new Promise((r) => child.once('exit', r));
    if (this.state === 'ready') {
      try { await this.request('shutdown', null, { timeout: 2000 }); } catch { /* unresponsive: killed below */ }
      this.notify('exit');
    }
    const t = setTimeout(() => killTree(child), this.state === 'ready' ? 1000 : 0);
    await exited; clearTimeout(t);
  }

  send(msg) {
    if (!this.child) return false;
    this.host.trace(this, '→', msg);
    this.child.stdin.write(encodeMessage({ jsonrpc: '2.0', ...msg }));
    return true;
  }
  notify(method, params) { this.send(params === undefined ? { method } : { method, params }); }
  request(method, params, { timeout = this.host.timeoutMs, onId } = {}) {
    const id = ++this.seq; onId?.(id);
    return new Promise((resolve, reject) => {
      if (!this.child) return reject(new Error('Language server is not running'));
      const timer = timeout ? setTimeout(() => this.cancel(id, new Error(`${method} timed out after ${timeout} ms`)), timeout) : null;
      this.pending.set(id, { resolve, reject, timer, method });
      this.send({ id, method, params });
    });
  }
  cancel(id, reason = Object.assign(new Error('Request cancelled'), { code: -32800 })) {
    const p = this.pending.get(id); if (!p) return false;
    clearTimeout(p.timer); this.pending.delete(id);
    this.notify('$/cancelRequest', { id });
    p.reject(reason);
    return true;
  }

  onMessage(msg) {
    this.host.trace(this, '←', msg);
    if (msg.method === undefined) {
      const p = this.pending.get(msg.id); if (!p) return;
      clearTimeout(p.timer); this.pending.delete(msg.id);
      if (msg.error) p.reject(Object.assign(new Error(msg.error.message), { code: msg.error.code })); else p.resolve(msg.result ?? null);
    } else if (msg.id !== undefined) this.answer(msg);
    else this.onNotification(msg.method, msg.params || {});
  }
  async answer({ id, method, params }) {
    try { this.send({ id, result: (await this.serverRequest(method, params || {})) ?? null }); }
    catch (e) { this.send({ id, error: { code: e.code ?? -32603, message: e.message } }); }
  }
  serverRequest(method, params) {
    switch (method) {
      case 'workspace/configuration': return params.items.map((it) => lookup(this.config.settings, it.section) ?? null);
      case 'workspace/workspaceFolders': return [{ uri: pathToUri(this.root), name: path.basename(this.root) }];
      case 'window/workDoneProgress/create': return null;
      case 'workspace/diagnostic/refresh': for (const d of this.docs.values()) this.pull(d); return null;
      case 'client/registerCapability': for (const r of params.registrations) this.registrations.set(r.id, r.method); this.host.onState(this); return null;
      case 'client/unregisterCapability': for (const r of params.unregisterations || params.unregistrations || []) this.registrations.delete(r.id); this.host.onState(this); return null;
      case 'workspace/applyEdit': { // a server may only edit files in its workspace or documents open in TextMason
        const outside = this.host.outside(workspaceEditEntries(params.edit).map((e) => uriToPath(e.uri, this.host.platform) || e.uri), [this.root]);
        if (!outside.length) return this.host.askRenderer(this, method, params);
        this.host.log(this, 'error', `Refused workspace/applyEdit outside the workspace: ${outside.join(', ')}`);
        return { applied: false, failureReason: 'Edits outside the workspace are not allowed' };
      }
      case 'window/showMessageRequest': return this.host.askRenderer(this, method, params);
      default: throw Object.assign(new Error(`Unhandled method ${method}`), { code: -32601 });
    }
  }
  onNotification(method, params) {
    if (method === 'textDocument/publishDiagnostics') this.host.onDiagnostics(this, params);
    else if (method === 'window/showMessage') this.host.emit({ type: 'message', name: this.name, level: params.type, text: params.message });
    else if (method === 'window/logMessage') this.host.log(this, params.type === 1 ? 'error' : 'info', params.message);
    else if (method === '$/progress') this.host.emit({ type: 'progress', key: this.key, name: this.name, token: params.token, value: params.value });
  }

  // ---- document sync (the server copy of each document is kept so a restarted server can be re-synced)
  syncKind() { const s = this.capabilities?.textDocumentSync; return typeof s === 'number' ? s : s?.change ?? 1; }
  open(doc) {
    this.docs.set(doc.key, doc);
    if (this.state !== 'ready') return;
    this.notify('textDocument/didOpen', { textDocument: { uri: doc.uri, languageId: doc.languageId, version: doc.version, text: doc.text } });
    this.pull(doc);
  }
  change(doc, version, changes) {
    doc.text = applyContentChanges(doc.text, changes); doc.version = version;
    if (this.state !== 'ready' || this.syncKind() === 0) return;
    this.notify('textDocument/didChange', { textDocument: { uri: doc.uri, version }, contentChanges: this.syncKind() === 2 ? changes : [{ text: doc.text }] });
    this.pull(doc);
  }
  /** Pull diagnostics (LSP 3.17) for servers that do not publish them, e.g. TypeScript 7. */
  pull(doc) {
    if (!this.capabilities.diagnosticProvider) return;
    clearTimeout(doc.pullTimer);
    doc.pullTimer = setTimeout(async () => {
      const version = doc.version;
      try {
        const r = await this.request('textDocument/diagnostic', { textDocument: { uri: doc.uri }, previousResultId: doc.resultId });
        if (r?.kind !== 'full' || this.docs.get(doc.key) !== doc) return;
        doc.resultId = r.resultId;
        this.host.onDiagnostics(this, { uri: doc.uri, version, diagnostics: r.items });
      } catch (e) { this.host.log(this, 'info', `Diagnostics for ${doc.path}: ${e.message}`); }
    }, this.host.pullDelayMs);
  }
  save(doc) {
    if (this.state !== 'ready') return;
    const s = this.capabilities?.textDocumentSync;
    if (typeof s === 'object' && s.save) this.notify('textDocument/didSave', { textDocument: { uri: doc.uri }, ...(s.save.includeText ? { text: doc.text } : {}) });
  }
  close(doc) {
    clearTimeout(doc.pullTimer); this.docs.delete(doc.key);
    if (this.state === 'ready') this.notify('textDocument/didClose', { textDocument: { uri: doc.uri } });
  }
}

export class LspManager {
  constructor({ emit, getSettings, platform = process.platform, env = process.env, timeoutMs = 10000, startTimeoutMs = 120000, backoffMs = 500, rendererTimeoutMs = 60000, pullDelayMs = 250, idleMs = 60000, trust = getTrust }) {
    Object.assign(this, { emit, getSettings, platform, env, timeoutMs, startTimeoutMs, backoffMs, rendererTimeoutMs, pullDelayMs, idleMs, trust });
    this.folder = null; this.gates = new Map(); this.opening = new Map();
    this.servers = new Map(); this.docs = new Map(); this.tokens = new Map(); this.asks = new Map(); this.askSeq = 0; this.logBuf = []; this.resolved = new Map();
  }
  setting(k, d) { const v = this.getSettings()[k]; return v === undefined ? d : v; }
  keyOf(p) { return this.platform === 'linux' ? p : p.toLowerCase(); }

  // ---- logging ("Language Servers" output channel)
  log(server, level, text) {
    if (LOG_LEVELS.indexOf(level) > LOG_LEVELS.indexOf(this.setting('lsp.log', 'info'))) return;
    this.logBuf.push(`[${new Date().toISOString().slice(11, 23)}] [${server.name}] ${text}`);
    if (!this.logTimer) this.logTimer = setTimeout(() => { this.logTimer = null; this.emit({ type: 'log', lines: this.logBuf.splice(0) }); }, 100);
  }
  trace(server, dir, msg) {
    const level = this.setting('lsp.log', 'info'); if (level !== 'messages' && level !== 'verbose') return;
    const what = msg.method ? `${msg.method}${msg.id !== undefined ? ` #${msg.id}` : ''}` : `response #${msg.id}${msg.error ? ` error ${msg.error.code}: ${msg.error.message}` : ''}`;
    const body = level === 'verbose' ? ' ' + JSON.stringify(msg.params ?? msg.result ?? null).slice(0, 4000) : '';
    this.log(server, 'messages', `${dir} ${what}${body}`);
  }

  // ---- host callbacks from LspServer
  onState(server, detail) { this.emit({ type: 'state', ...server.info(), detail }); }
  onDiagnostics(server, params) {
    const p = uriToPath(params.uri, this.platform); if (!p) return;
    this.emit({ type: 'diagnostics', key: server.key, path: p, version: params.version, diagnostics: Array.isArray(params.diagnostics) ? params.diagnostics : [] });
  }
  askRenderer(server, method, params) {
    const id = ++this.askSeq;
    return new Promise((resolve) => {
      const timer = setTimeout(() => { this.asks.delete(id); resolve(method === 'workspace/applyEdit' ? { applied: false, failureReason: 'timed out' } : null); }, this.rendererTimeoutMs);
      this.asks.set(id, (v) => { clearTimeout(timer); resolve(v); });
      this.emit({ type: 'request', id, name: server.name, method, params });
    });
  }
  respond(id, result) { const f = this.asks.get(id); if (!f) return false; this.asks.delete(id); f(result); return true; }

  // ---- servers
  configs() {
    return serverConfigs(this.setting('lsp.servers', {})).map((c) => {
      if (!this.resolved.has(c.command)) this.resolved.set(c.command, which(c.command, { platform: this.platform, env: this.env }));
      return { ...c, resolved: this.resolved.get(c.command), relative: !path.isAbsolute(c.command) && /[\\/]/.test(c.command) };
    });
  }
  available() { return this.configs().map((c) => ({ id: c.id, command: c.command, languages: c.languages, path: c.resolved })); }
  configure() {
    this.resolved.clear(); this.gates.clear();
    if (!this.setting('lsp.enabled', true)) return this.dispose().then(() => true);
    const byId = new Map(this.configs().map((c) => [c.id, c]));
    for (const s of this.servers.values()) {
      const c = byId.get(s.config.id);
      if (!c || c.resolved !== s.config.resolved || JSON.stringify(c.args) !== JSON.stringify(s.config.args)) { this.stopServer(s.key); continue; }
      s.config = c;
      if (s.state === 'ready') s.notify('workspace/didChangeConfiguration', { settings: c.settings ?? null });
    }
    return Promise.resolve(true);
  }
  list() { return [...this.servers.values()].map((s) => ({ ...s.info(), documents: s.docs.size })); }
  async restart(key) {
    const s = this.servers.get(key); if (!s) return false;
    await s.stop(); s.restarts = 0; s.start(); return true;
  }
  async stopServer(key) {
    const s = this.servers.get(key); if (!s) return false;
    this.servers.delete(key); clearTimeout(s.idleTimer);
    for (const [k, srv] of this.docs) if (srv === s) this.docs.delete(k);
    await s.stop(); return true;
  }
  running() { return [...this.servers.values()].some((s) => s.child); }
  async dispose() { await Promise.all([...this.servers.keys()].map((k) => this.stopServer(k))); }

  // ---- workspace boundary and trust
  inside(p, roots) {
    const k = (x) => this.keyOf(realPath(x)); const rp = k(p);
    return roots.some((r) => r && (rp === k(r) || rp.startsWith(k(r).replace(/[\\/]$/, '') + path.sep)));
  }
  /** Paths that are neither open documents nor inside the open folder or one of `roots` (URIs that are not files count as outside). */
  outside(paths, roots = []) { return paths.filter((p) => !path.isAbsolute(p) || !(this.docs.has(this.keyOf(p)) || this.inside(p, [this.folder, ...roots]))); }
  /**
   * Final server config for a root, or null. A command or TypeScript library that lives inside the workspace only
   * runs once the user trusts the folder; typescript-language-server gets an explicit tsserver path so it never
   * picks up a workspace copy of TypeScript on its own.
   */
  async prepare(c, root) {
    const cfg = { ...c, resolved: c.relative ? which(path.resolve(root, c.command), { platform: this.platform, env: this.env }) : c.resolved };
    if (!cfg.resolved) return null;
    const trustDir = this.folder && this.inside(root, [this.folder]) ? this.folder : root;
    if (c.id === 'typescript' && !c.initializationOptions?.tsserver) {
      const local = workspaceTsserver(root); const global = globalTsserver(cfg.resolved);
      const js = local && (!global || (await this.trust().isTrusted(trustDir))) ? local : global;
      if (!js) return null; // only TypeScript 7 is installed: the tsgo preset serves these files
      cfg.initializationOptions = { ...c.initializationOptions, tsserver: { path: js } };
    }
    const local = [cfg.resolved, cfg.initializationOptions?.tsserver?.path].filter((p) => typeof p === 'string' && path.isAbsolute(p) && this.inside(p, [root, this.folder]));
    if (!local.length) return cfg;
    const ok = await this.trust().request(trustDir, `Start language server ${path.basename(cfg.resolved)} from this folder (${local.join(', ')})`).catch(() => false);
    if (!ok) this.emit({ type: 'message', name: c.id, level: 2, text: `Not started: ${path.basename(cfg.resolved)} comes from a folder you have not trusted.` });
    return ok ? cfg : null;
  }

  // ---- documents
  async open({ path: file, languageId, text, version, folder }) {
    if (!this.setting('lsp.enabled', true)) return null;
    if (folder) this.folder = folder;
    const k = this.keyOf(file); const ticket = {}; this.opening.set(k, ticket);
    const P = this.platform === 'win32' ? path.win32 : path.posix;
    let config = null, root;
    for (const c of this.configs().filter((x) => (x.resolved || x.relative) && x.languages.includes(languageId))) {
      root = findRoot(file, c.rootPatterns, folder || null, { P });
      const gate = `${c.id}\u0000${root}`;
      if (!this.gates.has(gate)) this.gates.set(gate, this.prepare(c, root));
      config = await this.gates.get(gate); if (config) break;
    }
    if (this.opening.get(k) !== ticket) return null; // closed or re-opened while waiting
    this.opening.delete(k);
    if (!config) return null;
    const skey = `${config.id}\u0000${root}`;
    let server = this.servers.get(skey);
    if (!server) { server = new LspServer(config, root, this); this.servers.set(skey, server); server.start(); }
    clearTimeout(server.idleTimer);
    const prev = this.docs.get(k); if (prev) prev.close(prev.docs.get(k));
    server.open({ key: k, path: file, uri: pathToUri(file), languageId: lspLanguageId(languageId, file), version, text });
    this.docs.set(k, server);
    return server.info();
  }
  doc(file) { const k = this.keyOf(file); const s = this.docs.get(k); return s ? { server: s, doc: s.docs.get(k) } : null; }
  change({ path: file, version, changes }) { const d = this.doc(file); if (!d) return false; d.server.change(d.doc, version, changes); return true; }
  save({ path: file }) { const d = this.doc(file); if (!d) return false; d.server.save(d.doc); return true; }
  close({ path: file }) {
    this.opening.delete(this.keyOf(file));
    const d = this.doc(file); if (!d) return false;
    const s = d.server; s.close(d.doc); this.docs.delete(d.doc.key);
    this.emit({ type: 'diagnostics', key: s.key, path: file, diagnostics: [] });
    if (!s.docs.size) { clearTimeout(s.idleTimer); s.idleTimer = setTimeout(() => { if (!s.docs.size) this.stopServer(s.key); }, this.idleMs); s.idleTimer.unref?.(); }
    return true;
  }
  async request(file, method, params, token) {
    const d = this.doc(file); if (!d) return null;
    await d.server.ready;
    const full = method.startsWith('textDocument/') ? { ...params, textDocument: { uri: d.doc.uri } } : params;
    try { return await d.server.request(method, full, { onId: (id) => token != null && this.tokens.set(token, { server: d.server, id }) }); }
    finally { if (token != null) this.tokens.delete(token); }
  }
  cancel(token) { const t = this.tokens.get(token); if (!t) return false; this.tokens.delete(token); return t.server.cancel(t.id); }
  async workspaceSymbol(query) {
    const ready = [...this.servers.values()].filter((s) => s.state === 'ready' && s.capabilities.workspaceSymbolProvider);
    const lists = await Promise.all(ready.map((s) => s.request('workspace/symbol', { query }).catch(() => null)));
    return lists.flatMap((l, i) => (l || []).map((sym) => ({ ...sym, path: sym.location?.uri ? uriToPath(sym.location.uri, this.platform) : null, server: ready[i].name })));
  }
}

// ---- IPC (renderer bridge). Every renderer-supplied value is validated here.
const str = (v, name) => { if (typeof v !== 'string' || !v) throw new Error(`${name} must be a non-empty string`); return v; };
const int = (v, name) => { if (!Number.isInteger(v)) throw new Error(`${name} must be an integer`); return v; };
const obj = (v, name) => { if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error(`${name} must be an object`); return v; };
function changes(list) {
  if (!Array.isArray(list)) throw new Error('changes must be an array');
  return list.map((c) => ({ ...(c.range ? { range: obj(c.range, 'range') } : {}), text: String(c.text) }));
}
export function registerLspIpc(handle, mgr) {
  handle('lsp:open', (a) => { obj(a, 'document'); return mgr.open({ path: str(a.path, 'path'), languageId: str(a.languageId, 'languageId'), text: String(a.text ?? ''), version: int(a.version, 'version'), folder: typeof a.folder === 'string' ? a.folder : null }); });
  handle('lsp:change', (a) => { obj(a, 'change'); return mgr.change({ path: str(a.path, 'path'), version: int(a.version, 'version'), changes: changes(a.changes) }); });
  handle('lsp:save', (p) => mgr.save({ path: str(p, 'path') }));
  handle('lsp:close', (p) => mgr.close({ path: str(p, 'path') }));
  handle('lsp:request', (p, method, params, token) => {
    if (!REQUEST_METHODS.has(method)) throw new Error(`LSP method not allowed: ${method}`);
    // the editor cancels requests constantly while typing: a cancelled request answers null instead of an error
    return mgr.request(str(p, 'path'), method, params ?? {}, Number.isInteger(token) ? token : null).catch((e) => { if (e?.code === -32800) return null; throw e; });
  });
  handle('lsp:cancel', (token) => mgr.cancel(int(token, 'token')));
  handle('lsp:workspaceSymbol', (q) => mgr.workspaceSymbol(String(q ?? '')));
  handle('lsp:servers', () => ({ running: mgr.list(), available: mgr.available() }));
  handle('lsp:restart', (key) => mgr.restart(str(key, 'key')));
  handle('lsp:stop', (key) => mgr.stopServer(str(key, 'key')));
  handle('lsp:respond', (id, result) => mgr.respond(int(id, 'id'), result ?? null));
  handle('lsp:configure', () => mgr.configure());
  handle('lsp:outside', (paths) => { if (!Array.isArray(paths)) throw new Error('paths must be an array'); return mgr.outside(paths.map((p) => str(p, 'path')), mgr.list().map((s) => s.root)); });
}
