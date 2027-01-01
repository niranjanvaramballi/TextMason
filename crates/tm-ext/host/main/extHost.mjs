// Extension host: runs extension code in an Electron utilityProcess (never in main or the renderer).
// Talks to main over parentPort. Each extension's activate/commands/providers run inside try/catch so one
// failing extension does not stop the others; main restarts the whole host if it dies.
import Module from 'node:module';
import crypto from 'node:crypto';
import fsp from 'node:fs/promises';
import { realpathSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { BUILTIN_COMMAND_ALLOWLIST } from '../core/extManifest.mjs';

const API_KEY = Symbol.for('textmason.extensionApi');
const SPAWN_MODULES = new Set(['child_process', 'worker_threads', 'cluster']);
// Modules that can undo the guards below (hooks, code evaluation without a file, debugger, native code)
const FULL_ACCESS_MODULES = new Set(['module', 'vm', 'v8', 'inspector', 'inspector/promises', 'wasi', 'repl', 'trace_events']);
const NETWORK_MODULES = new Set(['net', 'tls', 'http', 'https', 'http2', 'dgram', 'dns', 'dns/promises']);
const FS_MODULES = new Set(['fs', 'fs/promises']);
const NETWORK_GLOBALS = ['fetch', 'WebSocket', 'EventSource'];
const NO_FILE = Object.freeze({ id: 'code that does not come from an extension file', permissions: [] });
export const ACTIVATE_TIMEOUT_MS = 10000;

const errText = (e) => (e && e.message) || String(e);

export function createHost({ send: post, activateTimeout = ACTIVATE_TIMEOUT_MS }) {
  let key = null; // per-host secret from main: proves a message comes from the host, not from extension code using the port
  const send = (m) => post(key ? { ...m, k: key } : m);
  const apiSecret = crypto.randomUUID();
  const exts = new Map(); // id -> record
  const commands = new Map(); // command id -> { ext, fn }
  const providers = new Map(); // handle -> { ext, kind, provider }
  const listeners = { open: [], change: [], save: [], close: [], active: [] };
  const docs = new Map(); // uri -> { uri, path, languageId, version, text }
  const pending = new Map(); let seq = 0; let handles = 0;
  const editor = { activeUri: null, selections: [] };
  const workspace = { rootPath: null, config: {} };
  const winCase = process.platform === 'win32';
  const norm = (p) => (winCase ? p.toLowerCase() : p);

  const log = (ext, level, text) => send({ t: 'log', ext, level, text });
  const setState = (rec, state, error) => { rec.state = state; rec.error = error || null; send({ t: 'state', ext: rec.id, state, error: rec.error }); };
  const notify = (ext, method, params) => send({ t: 'notify', ext, method, params });
  const request = (ext, method, params) => new Promise((resolve, reject) => { const id = ++seq; pending.set(id, { resolve, reject }); send({ t: 'req', id, ext, method, params }); });

  // ---- which extension does a file or call stack belong to?
  const extForFile = (file) => {
    if (!file) return null; const f = norm(path.resolve(file));
    for (const rec of exts.values()) if (f.startsWith(rec.root)) return rec;
    return null;
  };
  const extForUrl = (url) => (url && url.startsWith('file:') ? extForFile(fileURLToPath(url)) : null);
  const FRAME = /(file:\/\/[^()]+?|(?:[A-Za-z]:)?[\\/][^():]+):\d+:\d+/g;
  const extForStack = (stack = new Error().stack) => {
    for (const line of (stack || '').split('\n').slice(1)) {
      for (const [, loc] of line.matchAll(FRAME)) { const rec = loc.startsWith('file:') ? extForUrl(loc) : extForFile(loc); if (rec) return rec; }
    }
    return null;
  };
  const insideExt = (rec, file) => rec !== NO_FILE && norm(path.resolve(file)).startsWith(rec.root);
  const checkModule = (rec, specifier) => {
    const name = specifier.replace(/^node:/, ''); const has = (p) => rec.permissions.includes(p);
    if ((SPAWN_MODULES.has(name) || FULL_ACCESS_MODULES.has(name)) && !has('process.spawn')) throw new Error(`${rec.id}: "${specifier}" needs the "process.spawn" permission`);
    if (NETWORK_MODULES.has(name) && !has('network')) throw new Error(`${rec.id}: "${specifier}" needs the "network" permission`);
    if (FS_MODULES.has(name) && !has('workspace.read') && !has('workspace.write')) throw new Error(`${rec.id}: "${specifier}" needs the "workspace.read" or "workspace.write" permission (use api.extension.readFile for the extension's own files)`);
  };
  const needs = (rec, perm) => { if (!rec.permissions.includes(perm)) throw new Error(`${rec.id}: this API needs the "${perm}" permission`); };

  const lock = (obj, name, value) => Object.defineProperty(obj, name, { value, writable: false, configurable: false, enumerable: false });
  const denyFromExtension = (name, fn) => function guarded(...args) { const rec = extForStack(); if (rec) throw new Error(`${rec.id}: ${name} is not available to extensions`); return fn.apply(this, args); };

  /** Best-effort guards against accidental or casual misuse. Not a sandbox: see docs/EXTENSIONS.md. */
  function installGuards() {
    lock(Error, 'stackTraceLimit', 200); lock(Error, 'prepareStackTrace', undefined); // attribution relies on plain V8 stack traces
    const builtinOf = new Map([...SPAWN_MODULES, ...NETWORK_MODULES, ...FS_MODULES, 'module', 'vm', 'v8'].map((n) => [process.getBuiltinModule(n), n])); // exports identity catches aliased names
    const load = Module._load; const resolveFilename = Module._resolveFilename;
    lock(Module, '_resolveFilename', resolveFilename);
    lock(Module, '_load', function guardedLoad(request, parent, ...rest) {
      const own = extForFile(parent?.filename); const rec = own || extForStack();
      if (!rec) return load.call(this, request, parent, ...rest);
      if (own && request === 'textmason') return own.api;
      checkModule(rec, request);
      const target = resolveFilename.call(Module, request, parent, ...rest);
      if (!Module.isBuiltin(target) && !insideExt(rec, target)) throw new Error(`${rec.id}: cannot load "${request}" from outside the extension folder`);
      const exports = load.call(this, request, parent, ...rest);
      if (builtinOf.has(exports)) checkModule(rec, builtinOf.get(exports));
      return exports;
    });
    Module.registerHooks({
      resolve(specifier, context, next) {
        const parent = context.parentURL;
        const rec = extForUrl(parent) || (parent && !parent.startsWith('file:') ? NO_FILE : null);
        if (!rec) return next(specifier, context);
        if (specifier === 'textmason' && rec !== NO_FILE) return { url: 'textmason-api:' + encodeURIComponent(rec.id), shortCircuit: true };
        const scheme = /^([a-z][a-z0-9+.-]*):/i.exec(specifier)?.[1].toLowerCase();
        if (scheme && scheme !== 'file' && scheme !== 'node') throw new Error(`${rec.id}: imports from "${scheme}:" URLs are not allowed`);
        const r = next(specifier, context);
        if (r.url.startsWith('node:')) checkModule(rec, r.url);
        else if (!r.url.startsWith('file:') || !insideExt(rec, fileURLToPath(r.url))) throw new Error(`${rec.id}: cannot import "${specifier}" from outside the extension folder`);
        return r;
      },
      load(url, context, next) {
        if (!url.startsWith('textmason-api:')) return next(url, context);
        const id = JSON.stringify(decodeURIComponent(url.slice('textmason-api:'.length)));
        return { format: 'module', shortCircuit: true, source: `const api = globalThis[Symbol.for('textmason.extensionApi')](${id}, ${JSON.stringify(apiSecret)}); export default api; export const { commands, window, workspace, editor, languages, env, extension } = api;` };
      },
    });
    for (const name of ['registerHooks', 'register']) lock(Module, name, denyFromExtension(`module.${name}()`, Module[name]));
    lock(globalThis, API_KEY, (id, secret) => (secret === apiSecret ? exts.get(id)?.api : undefined));
    for (const g of NETWORK_GLOBALS) {
      const orig = globalThis[g]; if (typeof orig !== 'function') continue;
      lock(globalThis, g, function guardedNetwork(...args) { const rec = extForStack(); if (rec) needs(rec, 'network'); return new.target ? Reflect.construct(orig, args, new.target) : orig.apply(this, args); });
    }
    const getBuiltin = process.getBuiltinModule;
    lock(process, 'getBuiltinModule', function guardedBuiltin(id) { const rec = extForStack(); if (rec) checkModule(rec, String(id)); return getBuiltin.call(process, id); });
    for (const name of ['binding', '_linkedBinding', 'dlopen', 'reallyExit', 'abort']) if (typeof process[name] === 'function') lock(process, name, denyFromExtension(`process.${name}()`, process[name]));
    for (const name of ['kill', '_kill']) {
      const orig = process[name]; if (typeof orig !== 'function') continue;
      lock(process, name, function guardedKill(pid, ...rest) {
        const rec = extForStack();
        if (rec && (Number(pid) <= 0 || Number(pid) === process.pid || Number(pid) === process.ppid)) throw new Error(`${rec.id}: extensions may not signal the extension host or TextMason`);
        if (rec) needs(rec, 'process.spawn');
        return orig.call(process, pid, ...rest);
      });
    }
    lock(process, 'exit', () => { throw new Error('Extensions may not exit the extension host'); });
  }

  // ---- documents
  const docObject = (d) => d && Object.freeze({
    uri: d.uri, path: d.path, languageId: d.languageId, version: d.version, lineCount: d.text.split(/\r\n|\r|\n/).length,
    getText(range) {
      if (!range) return d.text;
      const lines = d.text.split(/\r\n|\r|\n/); const eol = /\r\n/.test(d.text) ? '\r\n' : '\n';
      const sl = range.startLineNumber - 1, el = range.endLineNumber - 1;
      if (sl === el) return (lines[sl] || '').slice(range.startColumn - 1, range.endColumn - 1);
      return [(lines[sl] || '').slice(range.startColumn - 1), ...lines.slice(sl + 1, el), (lines[el] || '').slice(0, range.endColumn - 1)].join(eol);
    },
  });
  const fire = (kind, doc) => { for (const { rec, fn } of [...listeners[kind]]) { try { fn(docObject(doc)); } catch (e) { log(rec.id, 'error', `${kind} listener failed: ${errText(e)}`); } } };

  // ---- API object handed to each extension
  function disposable(rec, dispose) { const d = { dispose() { const i = rec.subscriptions.indexOf(d); if (i >= 0) rec.subscriptions.splice(i, 1); dispose(); } }; rec.subscriptions.push(d); return d; }
  function listen(rec, kind) { return (fn) => { const entry = { rec, fn }; listeners[kind].push(entry); return disposable(rec, () => { listeners[kind] = listeners[kind].filter((x) => x !== entry); }); }; }
  function registerProvider(rec, kind, selector, provider, extra = {}) {
    const languages = (Array.isArray(selector) ? selector : [selector]).map((s) => (typeof s === 'string' ? s : s?.language)).filter(Boolean);
    if (!languages.length) throw new Error('a provider needs a language selector such as "toml"');
    const handle = ++handles; providers.set(handle, { ext: rec.id, kind, provider });
    notify(rec.id, 'provider.register', { handle, kind, languages, ...extra });
    return disposable(rec, () => { providers.delete(handle); notify(rec.id, 'provider.unregister', { handle }); });
  }

  function makeApi(rec) {
    const id = rec.id; let items = 0;
    const message = (severity) => (text, ...choices) => request(id, 'message.show', { severity, message: String(text), items: choices.map(String) });
    return Object.freeze({
      extension: Object.freeze({
        id, path: rec.dir, permissions: [...rec.permissions],
        async readFile(rel) { // the extension's own files, without the fs permission
          const file = await fsp.realpath(path.resolve(rec.dir, String(rel)));
          if (!insideExt(rec, file)) throw new Error(`${id}: ${rel} is outside the extension folder`);
          return fsp.readFile(file, 'utf8');
        },
      }),
      commands: Object.freeze({
        registerCommand(command, fn) {
          if (typeof fn !== 'function') throw new Error('registerCommand needs a function');
          if (commands.has(command)) throw new Error(`command ${command} is already registered by ${commands.get(command).ext}`);
          commands.set(command, { ext: id, fn }); notify(id, 'command.register', { command });
          return disposable(rec, () => { commands.delete(command); notify(id, 'command.unregister', { command }); });
        },
        executeCommand: async (command, ...args) => {
          if (commands.get(command)?.ext === id) return runCommand(command, args);
          if (commands.has(command) || !(BUILTIN_COMMAND_ALLOWLIST.has(command) || rec.commands.includes(command))) throw new Error(`${id}: executeCommand may run only the extension's own commands and the allowed TextMason commands (see docs/EXTENSIONS.md), not ${command}`);
          return request(id, 'command.execute', { command, args });
        },
      }),
      window: Object.freeze({
        showInformationMessage: message('info'), showWarningMessage: message('warn'), showErrorMessage: message('error'),
        showQuickPick: async (list, opts = {}) => { const arr = await list; const i = await request(id, 'quickPick', { items: arr.map((x) => (typeof x === 'string' ? { label: x } : { label: String(x.label), description: x.description, detail: x.detail })), placeholder: opts.placeHolder ?? opts.placeholder }); return i == null ? undefined : arr[i]; },
        showInputBox: async (opts = {}) => (await request(id, 'inputBox', { prompt: opts.prompt, value: opts.value, placeholder: opts.placeHolder ?? opts.placeholder })) ?? undefined,
        createOutputChannel(name) {
          const channel = String(name);
          const ch = { name: channel, append: (t) => notify(id, 'output.append', { channel, text: String(t) }), appendLine: (t) => notify(id, 'output.append', { channel, text: String(t) + '\n' }), clear: () => notify(id, 'output.clear', { channel }), show: () => notify(id, 'output.show', { channel }) };
          ch.dispose = disposable(rec, () => {}).dispose; return Object.freeze(ch);
        },
        createStatusBarItem(alignment = 'right', priority = 0) {
          const key = `${id}#${++items}`; const s = { text: '', tooltip: '', command: null, visible: false };
          const push = () => notify(id, 'status.update', { key, alignment: alignment === 'left' ? 'left' : 'right', priority: Number(priority) || 0, ...s });
          const d = disposable(rec, () => notify(id, 'status.dispose', { key }));
          const item = { show() { s.visible = true; push(); }, hide() { s.visible = false; push(); }, dispose: () => d.dispose() };
          for (const k of ['text', 'tooltip', 'command']) Object.defineProperty(item, k, { get: () => s[k], set: (v) => { s[k] = v == null ? null : String(v); if (s.visible) push(); }, enumerable: true });
          return Object.seal(item);
        },
      }),
      workspace: Object.freeze({
        get rootPath() { return workspace.rootPath; },
        get textDocuments() { return [...docs.values()].map(docObject); },
        async openTextDocument(p) {
          const open = [...docs.values()].find((d) => d.path && norm(path.resolve(d.path)) === norm(path.resolve(String(p)))); if (open) return docObject(open);
          needs(rec, 'workspace.read'); const r = await request(id, 'fs.read', { path: String(p) });
          return docObject({ uri: pathToFileURL(r.path).href, path: r.path, languageId: 'plaintext', version: 0, text: r.text });
        },
        onDidOpenTextDocument: listen(rec, 'open'), onDidChangeTextDocument: listen(rec, 'change'), onDidSaveTextDocument: listen(rec, 'save'), onDidCloseTextDocument: listen(rec, 'close'),
        getConfiguration(section = '') {
          const full = (k) => (section ? `${section}.${k}` : k);
          return Object.freeze({ get: (k, def) => (full(k) in workspace.config ? workspace.config[full(k)] : def), has: (k) => full(k) in workspace.config });
        },
        fs: Object.freeze({
          readFile: async (p) => { needs(rec, 'workspace.read'); return (await request(id, 'fs.read', { path: String(p) })).text; },
          writeFile: async (p, text) => { needs(rec, 'workspace.write'); return request(id, 'fs.write', { path: String(p), text: String(text) }); },
        }),
      }),
      editor: Object.freeze({
        get activeDocument() { return docObject(docs.get(editor.activeUri)) || undefined; },
        get selections() { return editor.selections.map((s) => ({ ...s })); },
        onDidChangeActiveDocument: listen(rec, 'active'),
        edit: (edits) => request(id, 'editor.edit', { uri: editor.activeUri, edits: edits.map((e) => ({ range: e.range, text: String(e.text ?? '') })) }),
        insertSnippet: (snippet, range) => request(id, 'editor.insertSnippet', { uri: editor.activeUri, snippet: String(snippet), range }),
      }),
      languages: Object.freeze({
        registerCompletionItemProvider: (sel, provider, ...triggerCharacters) => registerProvider(rec, 'completion', sel, provider, { triggerCharacters: triggerCharacters.map(String) }),
        registerHoverProvider: (sel, provider) => registerProvider(rec, 'hover', sel, provider),
        registerDocumentFormattingEditProvider: (sel, provider) => registerProvider(rec, 'formatting', sel, provider),
      }),
      env: Object.freeze({
        clipboard: Object.freeze({ readText: async () => { needs(rec, 'clipboard'); return request(id, 'clipboard.read', {}); }, writeText: async (t) => { needs(rec, 'clipboard'); return request(id, 'clipboard.write', { text: String(t) }); } }),
      }),
    });
  }

  // ---- activation
  async function activate(rec, event) {
    if (rec.state === 'active' || rec.state === 'failed') return;
    if (rec.activating) return rec.activating;
    setState(rec, 'activating');
    rec.activating = (async () => {
      let timer;
      try {
        const mod = await import(pathToFileURL(rec.mainPath).href);
        rec.module = mod.activate || mod.deactivate ? mod : mod.default || {};
        const run = Promise.resolve(typeof rec.module.activate === 'function' ? rec.module.activate(rec.api) : undefined);
        await Promise.race([run, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`activate() did not finish within ${activateTimeout / 1000} s`)), activateTimeout); })]);
        setState(rec, 'active'); log(rec.id, 'info', `activated (${event})`);
      } catch (e) {
        setState(rec, 'failed', errText(e)); log(rec.id, 'error', `activation failed: ${e?.stack || errText(e)}`);
        disposeAll(rec);
      } finally { clearTimeout(timer); rec.activating = null; }
    })();
    return rec.activating;
  }
  function disposeAll(rec) { for (const d of [...rec.subscriptions].reverse()) d.dispose(); }
  async function deactivate(rec) {
    if (rec.state === 'active' && typeof rec.module?.deactivate === 'function') {
      try { await Promise.race([rec.module.deactivate(), new Promise((r) => setTimeout(r, 2000))]); } catch (e) { log(rec.id, 'error', `deactivate failed: ${errText(e)}`); }
    }
    disposeAll(rec); setState(rec, 'inactive');
  }
  async function runCommand(command, args = []) {
    const c = commands.get(command); if (!c) throw new Error(`command not found: ${command}`);
    try { return await c.fn(...args); } catch (e) { log(c.ext, 'error', `command ${command} failed: ${e?.stack || errText(e)}`); throw new Error(`${command}: ${errText(e)}`); }
  }
  async function provide(handle, p) {
    const pr = providers.get(handle); if (!pr) return null;
    const doc = docObject(p.document ? { version: 0, ...p.document } : docs.get(p.uri));
    try {
      if (pr.kind === 'completion') return normalizeCompletions(await pr.provider.provideCompletionItems(doc, p.position));
      if (pr.kind === 'hover') { const h = await pr.provider.provideHover(doc, p.position); return h ? { contents: (Array.isArray(h.contents) ? h.contents : [h.contents]).map(String), range: h.range } : null; }
      return ((await pr.provider.provideDocumentFormattingEdits(doc, p.options || {})) || []).map((e) => ({ range: e.range, text: String(e.text ?? e.newText ?? '') }));
    } catch (e) { log(pr.ext, 'error', `${pr.kind} provider failed: ${errText(e)}`); return null; }
  }
  const normalizeCompletions = (r) => {
    const list = Array.isArray(r) ? r : r?.items || [];
    return list.map((c) => (typeof c === 'string' ? { label: c } : { label: String(c.label), kind: c.kind, detail: c.detail, documentation: c.documentation, insertText: c.insertText, snippet: !!c.snippet, sortText: c.sortText }));
  };

  const calls = {
    executeCommand: (p) => runCommand(p.command, p.args),
    provide: (p) => provide(p.handle, p),
    deactivate: async (p) => { const rec = exts.get(p.extension); if (rec) await deactivate(rec); },
    deactivateAll: async () => { await Promise.all([...exts.values()].map(deactivate)); },
    status: () => [...exts.values()].map((r) => ({ id: r.id, state: r.state, error: r.error })),
  };
  const events = {
    docOpen: (d) => { docs.set(d.uri, d); fire('open', d); },
    docChange: (d) => { const cur = docs.get(d.uri); if (!cur) return; Object.assign(cur, d); fire('change', cur); },
    docSave: (d) => { const cur = docs.get(d.uri); if (cur) fire('save', cur); },
    docClose: (d) => { const cur = docs.get(d.uri); if (!cur) return; docs.delete(d.uri); fire('close', cur); },
    active: (d) => { const changed = editor.activeUri !== (d.uri ?? null); editor.activeUri = d.uri ?? null; editor.selections = d.selections || []; if (changed) fire('active', docs.get(editor.activeUri)); },
    workspace: (d) => { workspace.rootPath = d.rootPath ?? null; },
    config: (d) => { workspace.config = d.config || {}; },
  };

  async function onMessage(m) {
    if (m.t === 'res') { const p = pending.get(m.id); if (!p) return; pending.delete(m.id); if (m.error) p.reject(new Error(m.error)); else p.resolve(m.result); return; }
    if (m.t === 'event') return events[m.name]?.(m.data || {});
    if (m.t === 'init') {
      key = m.key ?? null;
      for (const e of m.extensions) {
        const dir = realpathSync.native(path.resolve(e.dir)); // .native also expands Windows' short names (C:\\PROGRA~1)
        const rec = { commands: [], ...e, dir, root: norm(dir + path.sep), mainPath: path.resolve(dir, e.main), state: 'inactive', error: null, subscriptions: [], module: null, activating: null };
        rec.api = makeApi(rec); exts.set(e.id, rec);
      }
      workspace.rootPath = m.rootPath ?? null; workspace.config = m.config || {};
      return send({ t: 'res', id: m.id, result: true });
    }
    if (m.t === 'activate') {
      const hit = [...exts.values()].filter((r) => r.activationEvents.includes(m.event));
      await Promise.all(hit.map((r) => activate(r, m.event)));
      return send({ t: 'res', id: m.id, result: hit.map((r) => r.id) });
    }
    if (m.t === 'call') {
      try { send({ t: 'res', id: m.id, result: await (calls[m.method] || (() => { throw new Error('unknown call ' + m.method); }))(m.params || {}) }); }
      catch (e) { send({ t: 'res', id: m.id, error: errText(e) }); }
    }
  }
  const onUncaught = (e) => { const rec = extForStack(e?.stack); log(rec?.id || null, 'error', `uncaught error${rec ? '' : ' (extension unknown)'}: ${e?.stack || errText(e)}`); };
  return { onMessage, installGuards, onUncaught, exts };
}

// utilityProcess entry (Electron) or child_process.fork entry (tests)
const isEntry = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (process.parentPort || (isEntry && process.send)) {
  const port = process.parentPort;
  const send = port ? (m) => port.postMessage(m) : (m) => process.send(m);
  const host = createHost({ send });
  host.installGuards();
  process.on('uncaughtException', host.onUncaught); process.on('unhandledRejection', host.onUncaught);
  if (port) port.on('message', (e) => host.onMessage(e.data)); else process.on('message', (m) => host.onMessage(m));
}
