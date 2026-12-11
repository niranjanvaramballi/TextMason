// Extension manager (main process): install / uninstall / enable / disable, declarative contributions,
// and the extension host utilityProcess (start, restart with backoff, request routing).
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import crypto from 'node:crypto';
import { validateManifest, mergeContributions, workspaceGlobs, matchWorkspace, isActivationEvent, PERMISSIONS, BUILTIN_COMMAND_ALLOWLIST } from '../core/extManifest.mjs';
import { readZip, MAX_EXTENSION_BYTES } from '../core/zip.mjs';
import { stripJsonComments } from '../core/jsonc.mjs';

const PROVIDER_TIMEOUT = { completion: 1500, hover: 1500, formatting: 3000 };
const UI_METHODS = new Set(['message.show', 'quickPick', 'inputBox', 'command.execute']);
const SKIP_DIRS = new Set(['.git', 'node_modules']);
const RISKY_PERMISSIONS = ['process.spawn', 'network'];

const exists = (p) => fsp.stat(p).then(() => true, () => false);
const inside = (root, p) => { const rel = path.relative(root, p); return !!rel && !rel.startsWith('..') && !path.isAbsolute(rel); };
/** Resolve p inside root, following symlinks: the deepest existing ancestor must really be inside root. */
export async function containedPath(root, p) {
  const full = path.resolve(root, String(p));
  if (!inside(root, full)) throw new Error(`${p} is outside the workspace folder`);
  const rest = []; let probe = full;
  while (!(await fsp.lstat(probe).then(() => true, () => false))) { rest.unshift(path.basename(probe)); probe = path.dirname(probe); }
  const real = path.join(await fsp.realpath(probe).catch(() => { throw new Error(`${p}: cannot resolve ${probe}`); }), ...rest);
  if (!inside(await fsp.realpath(root), real)) throw new Error(`${p} is outside the workspace folder (through a link)`);
  return full;
}
const readJson = async (file) => JSON.parse(stripJsonComments(await fsp.readFile(file, 'utf8')));

/** Copy a folder tree, refusing symlinks and enforcing a size cap. Skips .git. */
export async function copyTree(from, to, { maxBytes = MAX_EXTENSION_BYTES } = {}) {
  let total = 0;
  const walk = async (src, dst) => {
    await fsp.mkdir(dst, { recursive: true });
    for (const e of await fsp.readdir(src, { withFileTypes: true })) {
      const s = path.join(src, e.name); const d = path.join(dst, e.name);
      if (e.isSymbolicLink()) throw new Error(`symbolic links are not allowed in extensions: ${s}`);
      if (e.isDirectory()) { if (e.name !== '.git') await walk(s, d); continue; }
      if (!e.isFile()) continue;
      total += (await fsp.stat(s)).size; if (total > maxBytes) throw new Error(`extension is larger than ${maxBytes / 1048576} MB`);
      await fsp.copyFile(s, d);
    }
  };
  await walk(from, to);
  return total;
}

export class ExtensionService {
  /**
   * @param {object} o
   * @param {string} o.root           <userData>/extensions
   * @param {string} o.appVersion
   * @param {() => object} o.fork     starts the extension host; returns { postMessage, on('message'|'exit'), kill }
   * @param {(payload) => void} o.emit sends an 'ext:event' payload to the renderer
   * @param {() => object} [o.getSettings]
   * @param {{ readText(): string, writeText(t: string): void }} [o.clipboard]
   */
  constructor({ root, appVersion, fork, emit, getSettings = () => ({}), clipboard = null, confirmRisky = async () => false, restartDelay = 1000, maxRestartDelay = 30000, rendererTimeout = 10000 }) {
    Object.assign(this, { root, appVersion, fork, emit, getSettings, clipboard, confirmRisky, restartDelay, maxRestartDelay, rendererTimeout });
    this.stateFile = path.join(root, 'extensions.json'); this.stagingDir = path.join(root, '.staging');
    this.installed = new Map(); this.staged = new Map(); this.prefs = {};
    this.host = null; this.hostReady = null; this.hostSeq = 0; this.waiters = new Map();
    this.rendererSeq = 0; this.rendererWaiters = new Map(); this.scanned = null; this.hostKey = null; this.registered = new Map();
    this.fired = new Set(); this.docs = new Map(); this.active = null; this.rootPath = null;
    this.crashes = 0; this.restartTimer = null; this.stopping = false; this.crashed = new Set();
    this.queue = Promise.resolve();
    fs.mkdirSync(root, { recursive: true });
    try { this.prefs = JSON.parse(fs.readFileSync(this.stateFile, 'utf8')).extensions || {}; } catch { this.prefs = {}; }
  }
  serial(fn) { const run = this.queue.then(fn); this.queue = run.catch(() => {}); return run; }
  log(text, level = 'info', ext = null) { this.emit({ type: 'log', level, text: `${level === 'error' ? '[error] ' : ''}${ext ? `[${ext}] ` : ''}${text}` }); }
  async savePrefs() { await fsp.writeFile(this.stateFile, JSON.stringify({ extensions: this.prefs }, null, 2)); }

  // ------------------------------------------------------------------ discovery
  loaded() { this.scanned ??= this.scan(); return this.scanned; }
  async scan() {
    const before = new Map(this.installed); this.installed.clear();
    for (const e of await fsp.readdir(this.root, { withFileTypes: true })) {
      if (!e.isDirectory() || e.name.startsWith('.')) continue;
      const dir = path.join(this.root, e.name); let pkg;
      try { pkg = await readJson(path.join(dir, 'package.json')); } catch (err) { this.log(`${e.name}: cannot read package.json (${err.message})`, 'error'); continue; }
      const { errors, warnings, manifest } = validateManifest(pkg, { appVersion: this.appVersion });
      const id = manifest?.id || `${pkg.publisher}.${pkg.name}`;
      const prev = this.installed.get(id);
      if (prev) { this.log(`${id}: ignoring ${e.name}, ${path.basename(prev.dir)} is also installed`, 'error'); continue; }
      const pref = this.prefs[id] || {};
      this.installed.set(id, { id, dir, manifest, pkg, errors, warnings, enabled: pref.enabled !== false && !errors.length, granted: pref.permissions || manifest?.permissions || [], state: errors.length ? 'invalid' : this.crashed.has(id) ? 'crashed' : before.get(id)?.state ?? 'inactive', error: errors.join('; ') || before.get(id)?.error || null });
    }
    return this.list();
  }
  list() {
    return [...this.installed.values()].map((r) => ({
      id: r.id, dir: r.dir, name: r.pkg.name, publisher: r.pkg.publisher, version: r.pkg.version, displayName: r.manifest?.displayName || r.pkg.displayName || r.pkg.name || r.id,
      description: r.manifest?.description || '', enabled: r.enabled, state: r.state, error: r.error, errors: r.errors, warnings: r.warnings,
      permissions: (r.manifest?.permissions || []).map((p) => ({ id: p, description: PERMISSIONS[p] })), hasCode: !!r.manifest?.main,
      activationEvents: r.manifest?.activationEvents || [], contributes: r.manifest?.contributes || null,
    })).sort((a, b) => a.displayName.localeCompare(b.displayName));
  }
  valid() { return [...this.installed.values()].filter((r) => r.manifest && r.enabled).sort((a, b) => a.id.localeCompare(b.id)); }
  codeExtensions() { return this.valid().filter((r) => r.manifest.main && !this.crashed.has(r.id)); }

  // ------------------------------------------------------------------ install / uninstall
  /** Read and validate a folder or .zip without installing it. Returns details for the confirmation dialog. */
  async inspect(source) {
    const src = path.resolve(source); const st = await fsp.stat(src).catch(() => null);
    if (!st) throw new Error(`not found: ${src}`);
    // Everything is validated and later installed from a private staged copy, so later changes to the source cannot slip in.
    const token = crypto.randomBytes(8).toString('hex'); const temp = path.join(this.stagingDir, token); let root = temp;
    try {
      if (st.isFile()) {
        if (!/\.zip$/i.test(src)) throw new Error('choose a folder or a .zip file');
        if (st.size > MAX_EXTENSION_BYTES) throw new Error(`archive is larger than ${MAX_EXTENSION_BYTES / 1048576} MB`);
        for (const e of readZip(await fsp.readFile(src))) {
          const out = path.join(temp, ...e.path.split('/'));
          if (e.dir) { await fsp.mkdir(out, { recursive: true }); continue; }
          await fsp.mkdir(path.dirname(out), { recursive: true }); await fsp.writeFile(out, e.data, { flag: 'wx' });
        }
        await fsp.mkdir(temp, { recursive: true });
        if (!(await exists(path.join(temp, 'package.json')))) { // archive with a single top-level folder
          const tops = await fsp.readdir(temp, { withFileTypes: true });
          if (tops.length === 1 && tops[0].isDirectory()) root = path.join(temp, tops[0].name);
        }
      } else if (st.isDirectory()) await copyTree(src, temp);
      else throw new Error('choose a folder or a .zip file');
      let pkg; try { pkg = await readJson(path.join(root, 'package.json')); } catch (e) { throw new Error(`no readable package.json: ${e.message}`); }
      const { errors, warnings, manifest } = validateManifest(pkg, { appVersion: this.appVersion });
      if (errors.length) throw new Error(`invalid extension: ${errors.join('; ')}`);
      if (manifest.main && !(await exists(path.join(root, manifest.main)))) throw new Error(`main file not found: ${manifest.main}`);
      this.staged.set(token, { root, temp, manifest });
      const cur = this.installed.get(manifest.id);
      return { token, id: manifest.id, displayName: manifest.displayName, version: manifest.version, publisher: manifest.publisher, description: manifest.description, hasCode: !!manifest.main, warnings, replaces: cur?.pkg.version || null, permissions: manifest.permissions.map((p) => ({ id: p, description: PERMISSIONS[p] })), contributes: manifest.contributes };
    } catch (e) { await fsp.rm(temp, { recursive: true, force: true }); throw e; }
  }
  async discard(token) { const s = this.staged.get(token); this.staged.delete(token); if (s) await fsp.rm(s.temp, { recursive: true, force: true }); return true; }

  install(token) {
    return this.serial(async () => {
      const s = this.staged.get(token); if (!s) throw new Error('nothing staged for this install; inspect the package again');
      this.staged.delete(token);
      const { manifest } = s; const target = path.join(this.root, `${manifest.id}-${manifest.version}`);
      try {
        const risky = manifest.permissions.filter((p) => RISKY_PERMISSIONS.includes(p));
        if (risky.length && !(await this.confirmRisky({ id: manifest.id, displayName: manifest.displayName, version: manifest.version, permissions: risky }))) throw new Error('installation cancelled');
        await this.stopHost();
        const old = this.installed.get(manifest.id); if (old) await fsp.rm(old.dir, { recursive: true, force: true });
        await fsp.rm(target, { recursive: true, force: true });
        await fsp.rename(s.root, target);
        this.prefs[manifest.id] = { enabled: true, permissions: manifest.permissions, installed: new Date().toISOString() };
        this.crashed.delete(manifest.id); await this.savePrefs();
      } finally { await fsp.rm(s.temp, { recursive: true, force: true }); }
      this.log(`installed ${manifest.id} ${manifest.version}${manifest.permissions.length ? ` (permissions: ${manifest.permissions.join(', ')})` : ''}`);
      return this.changed(manifest.id);
    });
  }
  uninstall(id) {
    return this.serial(async () => {
      const r = this.installed.get(id); if (!r) throw new Error(`not installed: ${id}`);
      await this.stopHost(); await fsp.rm(r.dir, { recursive: true, force: true });
      delete this.prefs[id]; this.crashed.delete(id); await this.savePrefs();
      this.log(`uninstalled ${id}`); return this.changed(id);
    });
  }
  setEnabled(id, enabled) {
    return this.serial(async () => {
      const r = this.installed.get(id); if (!r) throw new Error(`not installed: ${id}`);
      if (enabled && r.errors.length) throw new Error(`${id} cannot be enabled: ${r.error}`);
      await this.stopHost();
      this.prefs[id] = { ...this.prefs[id], enabled: !!enabled }; if (enabled) this.crashed.delete(id); await this.savePrefs();
      this.log(`${enabled ? 'enabled' : 'disabled'} ${id}`); return this.changed(id);
    });
  }
  reload() { return this.serial(async () => { await this.stopHost(); this.crashed.clear(); return this.changed(null); }); }
  async changed(id) {
    await this.scan(); this.emit({ type: 'changed', id });
    if (this.codeExtensions().length && this.fired.size) await this.ensureHost();
    return this.list();
  }

  // ------------------------------------------------------------------ declarative contributions (no extension code runs)
  async contributions() {
    const exts = this.valid(); const merged = mergeContributions(exts.map((r) => ({ manifest: r.manifest })));
    for (const c of merged.conflicts) this.log(c, 'error');
    const dirOf = (id) => this.installed.get(id).dir;
    const load = async (ext, rel, what) => { // rel is a validated relative path without ".."
      try { return await readJson(path.join(dirOf(ext), rel)); } catch (e) { this.log(`${what}: cannot read ${rel} (${e.message})`, 'error', ext); return null; }
    };
    for (const l of merged.languages) l.configuration = l.configuration ? await load(l.configuration.extension, l.configuration.path, `language ${l.id} configuration`) : null;
    for (const g of merged.grammars) g.data = await load(g.extension, g.path, `grammar for ${g.language}`);
    for (const s of merged.snippets) s.data = await load(s.extension, s.path, `snippets for ${s.language}`);
    for (const t of merged.themes) t.data = await load(t.extension, t.path, `theme ${t.id}`);
    return { ...merged, grammars: merged.grammars.filter((g) => g.data), snippets: merged.snippets.filter((s) => s.data), themes: merged.themes.filter((t) => t.data), hasCode: this.codeExtensions().length > 0 };
  }
  config() {
    const out = {}; for (const r of this.valid()) for (const s of r.manifest.contributes.settings) if (s.default !== undefined) out[s.key] = s.default;
    return { ...out, ...this.getSettings() };
  }

  // ------------------------------------------------------------------ extension host lifecycle
  ensureHost() {
    if (this.hostReady) return this.hostReady;
    const exts = this.codeExtensions(); if (!exts.length) return Promise.resolve(null);
    this.hostReady = (async () => {
      const proc = this.fork(); this.host = proc; this.hostStarted = Date.now(); this.stopping = false;
      proc.on('message', (m) => this.onHostMessage(proc, m));
      proc.on('exit', (code) => this.onHostExit(proc, code));
      this.hostKey = crypto.randomBytes(16).toString('hex'); this.registered = new Map();
      await this.hostCall({ t: 'init', key: this.hostKey, extensions: exts.map((r) => ({ id: r.id, dir: r.dir, main: r.manifest.main, permissions: r.granted, activationEvents: r.manifest.activationEvents, commands: r.manifest.contributes.commands.map((c) => c.id) })), rootPath: this.rootPath, config: this.config() });
      for (const d of this.docs.values()) this.post({ t: 'event', name: 'docOpen', data: d });
      if (this.active) this.post({ t: 'event', name: 'active', data: this.active });
      for (const e of this.fired) await this.hostCall({ t: 'activate', event: e });
      return proc;
    })();
    this.hostReady.catch((e) => this.log(`extension host failed to start: ${e.message}`, 'error'));
    return this.hostReady;
  }
  post(m) { if (this.host) this.host.postMessage(m); }
  hostCall(msg, timeout = 0) {
    const proc = this.host; if (!proc) return Promise.reject(new Error('extension host is not running'));
    return new Promise((resolve, reject) => {
      const id = ++this.hostSeq;
      const timer = timeout ? setTimeout(() => { this.waiters.delete(id); reject(new Error(`timed out after ${timeout} ms`)); }, timeout) : null;
      this.waiters.set(id, { resolve, reject, timer }); proc.postMessage({ ...msg, id });
    });
  }
  /** Gracefully stop the host: deactivate() every extension, then kill the process. */
  async stopHost() {
    clearTimeout(this.restartTimer); this.restartTimer = null;
    const proc = this.host; if (!proc) { this.hostReady = null; return; }
    this.stopping = true;
    await this.hostReady?.catch(() => {});
    await this.hostCall({ t: 'call', method: 'deactivateAll' }, 3000).catch(() => {});
    if (this.host === proc) this.dropHost();
    proc.kill();
    this.emit({ type: 'hostReset' });
  }
  dropHost() {
    this.host = null; this.hostReady = null;
    for (const w of this.waiters.values()) { clearTimeout(w.timer); w.reject(new Error('extension host stopped')); }
    this.waiters.clear();
    for (const r of this.installed.values()) if (r.state === 'active' || r.state === 'activating') r.state = 'inactive';
  }
  onHostExit(proc, code) {
    if (proc !== this.host) return;
    const activating = [...this.installed.values()].filter((r) => r.state === 'activating').map((r) => r.id);
    const wasStopping = this.stopping; this.dropHost();
    if (wasStopping) return;
    for (const id of activating) { this.crashed.add(id); this.installed.get(id).state = 'crashed'; this.emit({ type: 'state', id, state: 'crashed', error: 'the extension host exited while it was activating' }); }
    this.log(`extension host exited unexpectedly (code ${code})${activating.length ? `; not restarting ${activating.join(', ')} until it is re-enabled` : ''}`, 'error');
    this.emit({ type: 'hostReset' });
    if (Date.now() - this.hostStarted > 60000) this.crashes = 0;
    const delay = Math.min(this.restartDelay * 2 ** this.crashes++, this.maxRestartDelay);
    this.log(`restarting extension host in ${delay} ms`);
    this.restartTimer = setTimeout(() => { this.restartTimer = null; this.ensureHost(); }, delay);
  }
  onHostMessage(proc, m) {
    if (proc !== this.host) return;
    if (m.k !== this.hostKey) return this.log(`ignored a message to TextMason that did not come from the extension host itself (claimed extension: ${m.ext})`, 'error');
    if (m.t === 'res') { const w = this.waiters.get(m.id); if (!w) return; this.waiters.delete(m.id); clearTimeout(w.timer); if (m.error) w.reject(new Error(m.error)); else w.resolve(m.result); return; }
    if (m.t === 'log') return this.log(m.text, m.level, m.ext);
    if (m.t === 'state') { const r = this.installed.get(m.ext); if (r) { r.state = m.state; r.error = m.error; } return this.emit({ type: 'state', id: m.ext, state: m.state, error: m.error }); }
    if (m.t === 'notify') return this.onNotify(m.ext, m.method, m.params || {});
    if (m.t === 'req') {
      this.handleHostRequest(m.ext, m.method, m.params || {})
        .then((result) => proc.postMessage({ t: 'res', id: m.id, result }), (e) => proc.postMessage({ t: 'res', id: m.id, error: e.message }));
    }
  }
  /** Commands an extension may run or attach to a status bar item: its own, plus a few harmless built-ins. */
  commandAllowed(ext, command) {
    return BUILTIN_COMMAND_ALLOWLIST.has(command) || !!this.installed.get(ext)?.manifest?.contributes.commands.some((c) => c.id === command) || !!this.registered.get(ext)?.has(command);
  }
  onNotify(ext, method, params) {
    if (method === 'command.register') {
      const owner = this.valid().find((r) => r.id !== ext && r.manifest.contributes.commands.some((c) => c.id === params.command));
      if (owner) return this.log(`cannot register ${params.command}: it belongs to ${owner.id}`, 'error', ext);
      if (!this.registered.has(ext)) this.registered.set(ext, new Set());
      this.registered.get(ext).add(params.command);
    }
    if (method === 'status.update' && params.command && !this.commandAllowed(ext, params.command)) {
      this.log(`status bar item: command ${params.command} is not allowed for this extension`, 'error', ext); params.command = null;
    }
    this.emit({ type: 'notify', ext, method, params });
  }
  async handleHostRequest(ext, method, p) {
    const r = this.installed.get(ext); if (!r) throw new Error(`unknown extension ${ext}`);
    const need = (perm) => { if (!r.granted.includes(perm)) throw new Error(`${ext}: this API needs the "${perm}" permission`); };
    const wsPath = (p) => {
      if (!this.rootPath) throw new Error('no workspace folder is open');
      return containedPath(this.rootPath, p);
    };
    if (method === 'fs.read') { need('workspace.read'); const full = await wsPath(p.path); return { path: full, text: await fsp.readFile(full, 'utf8') }; }
    if (method === 'fs.write') { need('workspace.write'); const full = await wsPath(p.path); await fsp.mkdir(path.dirname(full), { recursive: true }); await fsp.writeFile(full, p.text); return true; }
    if (method === 'clipboard.read') { need('clipboard'); return this.clipboard.readText(); }
    if (method === 'clipboard.write') { need('clipboard'); this.clipboard.writeText(p.text); return true; }
    if (method === 'command.execute' && !this.commandAllowed(ext, p.command)) throw new Error(`${ext}: command ${p.command} is not allowed for extensions`);
    if (UI_METHODS.has(method) || method === 'editor.edit' || method === 'editor.insertSnippet') return this.askRenderer(ext, method, p, UI_METHODS.has(method) ? 0 : this.rendererTimeout);
    throw new Error(`unknown request ${method}`);
  }
  askRenderer(ext, method, params, timeout) {
    return new Promise((resolve, reject) => {
      const rid = ++this.rendererSeq;
      const timer = timeout ? setTimeout(() => { this.rendererWaiters.delete(rid); reject(new Error(`${method} timed out`)); }, timeout) : null;
      this.rendererWaiters.set(rid, { resolve, reject, timer });
      this.emit({ type: 'request', rid, ext, method, params });
    });
  }
  /** Renderer's answer to a request from the host. */
  respond(rid, payload = {}) {
    const w = this.rendererWaiters.get(rid); if (!w) return false;
    this.rendererWaiters.delete(rid); clearTimeout(w.timer);
    if (payload.error) w.reject(new Error(String(payload.error))); else w.resolve(payload.result ?? null);
    return true;
  }

  // ------------------------------------------------------------------ renderer-facing operations
  /** Fire an activation event ("onStartup", "onCommand:x", "onLanguage:y"). Returns the ids it activated. */
  async activate(event) {
    if (this.fired.has(event) && this.host) return [];
    const hit = this.codeExtensions().filter((r) => r.manifest.activationEvents.includes(event));
    if (!hit.length) return [];
    this.fired.add(event);
    const fresh = !this.hostReady; await this.ensureHost();
    return fresh ? hit.map((r) => r.id) : this.hostCall({ t: 'activate', event });
  }
  async setWorkspace(rootPath) {
    this.rootPath = rootPath ? path.resolve(rootPath) : null;
    this.post({ t: 'event', name: 'workspace', data: { rootPath: this.rootPath } });
    if (!this.rootPath) return [];
    const globs = [...new Set(this.codeExtensions().flatMap((r) => workspaceGlobs(r.manifest.activationEvents)))];
    if (!globs.length) return [];
    const files = await this.listWorkspace(this.rootPath); const out = [];
    for (const g of globs) if (matchWorkspace([g], files, { nocase: process.platform === 'win32' })) out.push(...(await this.activate('workspaceContains:' + g)));
    return out;
  }
  async listWorkspace(root, limit = 20000) {
    const out = []; const stack = [['', 0]];
    while (stack.length && out.length < limit) {
      const [rel, depth] = stack.pop(); let entries;
      try { entries = await fsp.readdir(path.join(root, rel), { withFileTypes: true }); } catch { continue; }
      for (const e of entries) {
        const r = rel ? `${rel}/${e.name}` : e.name;
        if (e.isDirectory()) { if (!SKIP_DIRS.has(e.name) && depth < 8) stack.push([r, depth + 1]); } else out.push(r);
      }
    }
    return out;
  }
  async executeCommand(command, args = []) {
    await this.activate('onCommand:' + command);
    if (!this.host) throw new Error(`no running extension provides ${command}`);
    return this.hostCall({ t: 'call', method: 'executeCommand', params: { command, args } });
  }
  async provide(handle, params) {
    if (!this.host) return null;
    const kind = params.kind in PROVIDER_TIMEOUT ? params.kind : 'completion';
    try { return await this.hostCall({ t: 'call', method: 'provide', params: { ...params, handle } }, PROVIDER_TIMEOUT[kind]); }
    catch (e) { this.log(`${kind} provider ${handle}: ${e.message}`, 'error'); return null; }
  }
  /** Document mirror from the renderer: open / change / save / close / active. */
  docEvent(name, data) {
    if (name === 'docOpen') this.docs.set(data.uri, data);
    else if (name === 'docChange') { const d = this.docs.get(data.uri); if (d) Object.assign(d, data); }
    else if (name === 'docClose') this.docs.delete(data.uri);
    else if (name === 'active') this.active = data;
    else if (name !== 'docSave') throw new Error(`unknown document event ${name}`);
    this.post({ t: 'event', name, data });
    return true;
  }
  configChanged() { this.post({ t: 'event', name: 'config', data: { config: this.config() } }); return true; }
  status() { return this.host ? this.hostCall({ t: 'call', method: 'status' }, 3000) : Promise.resolve([]); }
}

// ------------------------------------------------------------------ main-process wiring
const str = (v, name) => { if (typeof v !== 'string' || !v) throw new Error(`${name} must be a non-empty string`); return v; };
const obj = (v, name) => { if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error(`${name} must be an object`); return v; };

/** IPC handlers for the renderer, with argument validation. */
export function extensionHandlers(svc) {
  return {
    'ext:list': async () => { await svc.loaded(); return svc.list(); },
    'ext:inspect': (p) => svc.inspect(str(p, 'path')),
    'ext:install': (token) => svc.install(str(token, 'token')),
    'ext:discard': (token) => svc.discard(str(token, 'token')),
    'ext:uninstall': (id) => svc.uninstall(str(id, 'id')),
    'ext:setEnabled': (id, enabled) => svc.setEnabled(str(id, 'id'), enabled === true),
    'ext:reload': () => svc.reload(),
    'ext:contributions': async () => { await svc.loaded(); return svc.contributions(); },
    'ext:activate': async (event) => { if (!isActivationEvent(event) || event.startsWith('workspaceContains:')) throw new Error('invalid activation event'); await svc.loaded(); return svc.activate(event); },
    'ext:setWorkspace': async (root) => { await svc.loaded(); return svc.setWorkspace(root == null ? null : str(root, 'root')); },
    'ext:executeCommand': (id, args) => svc.executeCommand(str(id, 'command'), Array.isArray(args) ? args : []),
    'ext:provide': (handle, params) => { if (!Number.isInteger(handle)) throw new Error('handle must be an integer'); return svc.provide(handle, obj(params, 'params')); },
    'ext:docEvent': (name, data) => svc.docEvent(str(name, 'event'), obj(data, 'data')),
    'ext:respond': (rid, payload) => { if (!Number.isInteger(rid)) throw new Error('rid must be an integer'); return svc.respond(rid, payload && typeof payload === 'object' ? payload : {}); },
    'ext:configChanged': () => svc.configChanged(),
  };
}

/** Native confirmation for extensions that ask for process.spawn or network (shown by main, not the renderer). */
export function riskyInstallDialog(dialog, getWindow) {
  return async ({ displayName, version, id, permissions }) => (await dialog.showMessageBox(getWindow?.() || undefined, {
    type: 'warning', buttons: ['Install', 'Cancel'], defaultId: 1, cancelId: 1, noLink: true,
    message: `Install ${displayName} ${version}? It asks to ${permissions.map((p) => PERMISSIONS[p].toLowerCase()).join(' and ')}.`,
    detail: `Extension: ${id}\n\nExtensions run as Node.js programs on your computer. TextMason limits what they can do, but it cannot fully sandbox them. Install only extensions from authors you trust.`,
  })).response === 0;
}

/**
 * Create the service, register its IPC and stop the host (calling deactivate()) before the app quits.
 * trustAnswer ('trust' | 'cancel') replaces the native dialog in automated tests.
 */
export function installExtensions({ app, utilityProcess, clipboard, dialog, getWindow, trustAnswer, handle, emit, userData, getSettings, hostPath }) {
  const svc = new ExtensionService({
    root: path.join(userData, 'extensions'), appVersion: app.getVersion(), getSettings, clipboard, emit: (payload) => emit('ext:event', payload),
    confirmRisky: trustAnswer ? async () => trustAnswer === 'trust' : riskyInstallDialog(dialog, getWindow),
    fork: () => utilityProcess.fork(hostPath, [], { serviceName: 'TextMason Extension Host' }),
  });
  for (const [channel, fn] of Object.entries(extensionHandlers(svc))) handle(channel, fn);
  let quitting = false;
  app.on('before-quit', (e) => {
    if (quitting || !svc.host) return;
    quitting = true; e.preventDefault();
    svc.stopHost().finally(() => app.quit());
  });
  return svc;
}
