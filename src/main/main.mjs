// TextMason — main process entry.
import { app, BrowserWindow, protocol, ipcMain, dialog, shell, Menu, nativeTheme, utilityProcess, clipboard, session, crashReporter } from 'electron';
import path from 'node:path';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { FileService, FileWatcher, norm } from './fileService.mjs';
import { Stores, HotExit } from './stores.mjs';
import { ToolService, TerminalService, openExternalTerminal } from './processes.mjs';
import { PtyService } from './pty.mjs'; // ---- terminal
import { buildMenu } from './menu.mjs';
import { createGit } from './git.mjs';
import { createAskpass } from './gitAskpass.mjs'; // ---- git
import { createGitLocator, gitInstallHint, gitVersion } from './gitLocate.mjs'; // ---- git
import gitHelper from './askpass-helper.cjs'; // ---- git
import { compareFolders, compareBinary } from './folderCompare.mjs';
import { createSpellService } from './spell.mjs'; // ---- spell check
import { createTrust, setTrust, getTrust, trustDialog, trustFileFor } from './trust.mjs'; // ---- workspace trust
import { ENCODINGS } from '../core/encoding.mjs';
import { installExtensions } from './extensions.mjs'; // ---- extensions
import { registerDebug } from './debug.mjs'; // ---- debug
import { LspManager, registerLspIpc } from './lsp.mjs'; // ---- lsp

// ---- git: helper mode. Git starts this executable as its askpass program or rebase editor (gitAskpass.mjs):
// answer the one request and exit before any other startup work (no window, lock, session or journal).
const gitHelperRequest = gitHelper.helperRequest(process.argv, process.env);
if (gitHelperRequest) { app.exit(await gitHelper.runGitHelper(gitHelperRequest, process.env, (s) => fs.writeSync(1, s))); await new Promise(() => {}); }

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const APP_ROOT = path.resolve(__dirname, '..', '..');
const ORIGIN = 'textmason://app';
const isDev = !app.isPackaged;
// @test-hooks:start
// @prod-replacement: const TEST = { headless: false };
const TEST = { headless: !!process.env.TEXTMASON_HEADLESS, trustAnswer: process.env.TEXTMASON_TRUST_ANSWER || null };
if (process.env.TEXTMASON_USER_DATA) app.setPath('userData', process.env.TEXTMASON_USER_DATA);
// @test-hooks:end

// ---- Release guardrails: no debugging entry points in packaged builds (code protection)
const DEBUG_SWITCHES = ['remote-debugging-port', 'remote-debugging-pipe', 'inspect', 'inspect-brk', 'inspect-port', 'js-flags'];
if (app.isPackaged && (DEBUG_SWITCHES.some((s) => app.commandLine.hasSwitch(s)) || process.argv.some((a) => /^--(inspect|remote-debugging|js-flags)/.test(a)))) { app.exit(1); }

// ---- Protocol registration must happen before ready (TA-1)
protocol.registerSchemesAsPrivileged([
  { scheme: 'textmason', privileges: { standard: true, secure: true, supportFetchAPI: true, codeCache: true } },
  { scheme: 'textmason-preview', privileges: { standard: true, secure: true, supportFetchAPI: true } },
]);

// ---- Single instance (FR-F09)
const argvFiles = (argv, cwd) => {
  const args = argv.slice(isDev ? 2 : 1).filter((a) => !a.startsWith('-') && a !== '.');
  return args.map((a) => { const m = a.match(/^(.*?)(?::(\d+))?(?::(\d+))?$/); const p = path.resolve(cwd || process.cwd(), m[1]); return { path: p, line: m[2] ? +m[2] : undefined, column: m[3] ? +m[3] : undefined }; });
};
const wantsNewWindow = process.argv.includes('--new-window');
if (!wantsNewWindow && !app.requestSingleInstanceLock()) { app.quit(); process.exit(0); }

const userData = app.getPath('userData');
crashReporter.start({ uploadToServer: false, compress: true }); // NFR-11: crash dumps stay local (NFR-09 offline)
const stores = new Stores(path.join(userData, 'User'));
const settings = () => stores.settings();
const files = new FileService({ backupDir: path.join(userData, 'Backups'), getSettings: settings });
const hotExit = new HotExit(path.join(userData, 'HotExit'));
let mainWindow = null; let indexer = null; let indexerSeq = 0; const indexerWaiters = new Map();
const previewRoots = new Map();

const emit = (channel, payload) => { if (mainWindow && !mainWindow.isDestroyed()) mainWindow.webContents.send(channel, payload); };
const tools = new ToolService(emit);
// ---- git: trusted repositories (workspace trust) run with the user's config; credentials are asked through the UI
const gitAskpass = createAskpass({ emit, launch: [process.execPath, ...(app.commandLine.hasSwitch('no-sandbox') ? ['--no-sandbox'] : []), ...(app.isPackaged ? [] : [APP_ROOT])] });
const gitLocator = createGitLocator({ getSetting: () => settings()['git.path'] });
const git = createGit({ bin: () => gitLocator.resolve(), onMissing: () => gitLocator.invalidate(), missingHint: gitInstallHint(), trust: { isTrusted: (d) => getTrust().isTrusted(d), request: (d, why) => getTrust().request(d, why) }, askpass: gitAskpass, onProgress: (p) => emit('git:progress', p) });
const terminals = new TerminalService(emit, settings);
const watcher = new FileWatcher(async (p) => { const st = await files.stat(p); if (st.exists && files.isOwnWrite(p, { mtimeMs: st.mtime, size: st.size })) return; emit('fs:changed', { path: p, ...st }); });

// ---- Indexer utility process (TA §12.3.2)
function startIndexer() {
  indexer = utilityProcess.fork(path.join(APP_ROOT, 'src', 'indexer', 'indexer.mjs'), [], { serviceName: 'TextMason Indexer' });
  indexer.on('message', (m) => {
    const w = indexerWaiters.get(m.id); if (!w) return;
    if (w.stream) emit(w.stream, m);
    const terminal = ['done', 'error', 'lines', 'opened'].includes(m.type);
    if (terminal && w.resolve) { w.resolve(m); w.resolve = null; }
    if ((m.type === 'done' || m.type === 'error' || m.type === 'lines') && !w.keep) indexerWaiters.delete(m.id);
  });
  indexer.on('exit', () => { indexer = null; for (const w of indexerWaiters.values()) w.resolve?.({ type: 'error', message: 'indexer exited' }); indexerWaiters.clear(); setTimeout(startIndexer, 1000); });
}
function toIndexer(op, payload = {}, { stream = null, keep = false, resolveOn = null } = {}) {
  const id = ++indexerSeq;
  return { id, promise: new Promise((resolve) => { indexerWaiters.set(id, { resolve, stream, keep, resolveOn }); if (!indexer) startIndexer(); indexer.postMessage({ id, op, ...payload }); }) };
}

// ---- Protocol handlers (serve app files only; refuse traversal)
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.ttf': 'font/ttf', '.woff': 'font/woff', '.woff2': 'font/woff2', '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg', '.gif': 'image/gif', '.webp': 'image/webp', '.ico': 'image/x-icon', '.md': 'text/plain', '.txt': 'text/plain' };
const CSP = "default-src 'none'; script-src 'self'; worker-src 'self' blob:; style-src 'self' 'unsafe-inline'; font-src 'self' data:; img-src 'self' data: blob: textmason-preview:; connect-src 'self'; frame-src textmason-preview:; child-src textmason-preview:; base-uri 'self' textmason-preview:; form-action 'none'";
const ROUTES = [['/vendor/monaco/', path.join(APP_ROOT, 'node_modules', 'monaco-editor', 'min')], ['/core/', path.join(APP_ROOT, 'src', 'core')], ['/', path.join(APP_ROOT, 'src', 'renderer')]];
// ---- terminal: xterm.js assets, node-pty service (falls back to the Basic terminal when it cannot load) and its IPC
ROUTES.unshift(['/vendor/xterm/', path.join(APP_ROOT, 'node_modules', '@xterm', 'xterm')], ['/vendor/xterm-fit/', path.join(APP_ROOT, 'node_modules', '@xterm', 'addon-fit')]);
// @test-hooks:start
// @prod-replacement: const ptys = new PtyService({ emit, getSettings: settings });
const ptys = new PtyService({ emit, getSettings: settings, ...(process.env.TEXTMASON_NO_PTY ? { loader: () => { throw new Error('node-pty disabled by TEXTMASON_NO_PTY'); } } : {}) });
// @test-hooks:end
function registerPtyIpc() {
  handle('pty:info', () => ptys.info());
  handle('pty:create', (opts) => ptys.create(opts));
  handle('pty:write', (id, data) => ptys.write(id, data));
  handle('pty:resize', (id, cols, rows) => ptys.resize(id, cols, rows));
  handle('pty:ack', (id, chars) => ptys.ack(id, chars));
  handle('pty:cwd', (id) => ptys.cwd(id));
  handle('pty:kill', (id) => ptys.kill(id));
}
// A crashed or reloaded workbench page leaves no owner for its shells: kill them (Basic ones too); the new page starts fresh.
app.on('web-contents-created', (_e, wc) => ptys.watchOwner(wc, () => !wc.isDestroyed() && wc.getURL().startsWith(ORIGIN + '/'), () => terminals.dispose()));
// ---- end terminal
async function serveFrom(root, rel, extraHeaders = {}) {
  const full = path.normalize(path.join(root, rel));
  if (!full.startsWith(root)) return new Response('Forbidden', { status: 403 });
  try {
    const body = await fsp.readFile(full);
    return new Response(body, { headers: { 'content-type': MIME[path.extname(full).toLowerCase()] || 'application/octet-stream', ...extraHeaders } });
  } catch { return new Response('Not found', { status: 404 }); }
}
function registerProtocols() {
  protocol.handle('textmason', (req) => {
    const u = new URL(req.url); if (u.host !== 'app') return new Response('Forbidden', { status: 403 });
    const p = decodeURIComponent(u.pathname);
    for (const [prefix, root] of ROUTES) if (p.startsWith(prefix)) return serveFrom(root, p.slice(prefix.length) || 'index.html', p.endsWith('.html') || p === '/' ? { 'content-security-policy': CSP } : {});
    return new Response('Not found', { status: 404 });
  });
  protocol.handle('textmason-preview', (req) => { // TA-12: separate origin exposing only the previewed folder
    const u = new URL(req.url); const root = previewRoots.get(u.host); if (!root) return new Response('Forbidden', { status: 403 });
    return serveFrom(root, decodeURIComponent(u.pathname).replace(/^\/+/, ''), { 'content-security-policy': "default-src 'self' data: blob:; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src * data: blob:; connect-src 'none'; frame-ancestors textmason:" });
  });
}

// ---- Window
function windowStatePath() { return path.join(userData, 'window-state.json'); }
function createWindow() {
  let state = { width: 1400, height: 900 }; try { state = { ...state, ...JSON.parse(fs.readFileSync(windowStatePath(), 'utf8')) }; } catch { /* first run */ }
  mainWindow = new BrowserWindow({
    ...state, minWidth: 600, minHeight: 400, show: false, title: 'TextMason',
    backgroundColor: nativeTheme.shouldUseDarkColors ? '#16181d' : '#f6f6f4',
    icon: path.join(APP_ROOT, 'build', 'icon.png'),
    webPreferences: { preload: path.join(APP_ROOT, 'src', 'preload', 'preload.cjs'), contextIsolation: true, nodeIntegration: false, sandbox: true, webviewTag: false, devTools: !app.isPackaged, spellcheck: false, v8CacheOptions: 'code' },
  });
  if (state.maximized) mainWindow.maximize();
  mainWindow.once('ready-to-show', () => { if (!TEST.headless) mainWindow.show(); });
  mainWindow.webContents.setWindowOpenHandler(({ url }) => { if (/^https?:|^mailto:/.test(url)) shell.openExternal(url); return { action: 'deny' }; });
  mainWindow.webContents.on('will-navigate', (e, url) => { if (!url.startsWith(ORIGIN)) e.preventDefault(); });
  let closing = false; let closeTimer = null;
  mainWindow.on('close', (e) => {
    try { const b = mainWindow.getNormalBounds(); fs.writeFileSync(windowStatePath(), JSON.stringify({ ...b, maximized: mainWindow.isMaximized() })); } catch { /* ignore */ }
    if (closing) return; e.preventDefault(); emit('app:beforeClose');
    closeTimer = setTimeout(() => { closing = true; if (!mainWindow.isDestroyed()) mainWindow.destroy(); }, 5000); // safety net if the renderer hangs
  });
  ipcMain.removeHandler('app:closeConfirmed');
  ipcMain.handle('app:closeHold', () => { clearTimeout(closeTimer); return true; }); // renderer is asking the user
  ipcMain.handle('app:closeConfirmed', () => { closing = true; setImmediate(() => mainWindow && !mainWindow.isDestroyed() && mainWindow.destroy()); return true; });
  mainWindow.on('focus', () => emit('app:focus'));
  mainWindow.on('closed', () => { mainWindow = null; });
  // @test-hooks:start
  if (process.env.TEXTMASON_COVERAGE) { // test-only: V8 precise coverage of renderer code (NFR-07 reporting)
    mainWindow.webContents.debugger.attach('1.3');
    mainWindow.webContents.debugger.sendCommand('Profiler.enable').then(() => mainWindow.webContents.debugger.sendCommand('Profiler.startPreciseCoverage', { callCount: true, detailed: true }));
  }
  if (process.env.TEXTMASON_UAT) mainWindow.webContents.once('did-finish-load', () => setTimeout(() => runUat(mainWindow), Number(process.env.TEXTMASON_SMOKE_DELAY || 3000)));
  // @test-hooks:end
  if (app.isPackaged) mainWindow.webContents.on('devtools-opened', () => mainWindow.webContents.closeDevTools());
  mainWindow.loadURL(`${ORIGIN}/index.html`);
  // @test-hooks:start
  if (process.env.TEXTMASON_CONSOLE) mainWindow.webContents.on('console-message', (e) => console.log(`[renderer:${e.level}] ${e.message}`));
  if (process.env.TEXTMASON_SMOKE) { // automated smoke test hook (NFR-12): runs a script in the renderer and exits
    mainWindow.webContents.once('did-finish-load', () => setTimeout(async () => {
      let result; try { result = await mainWindow.webContents.executeJavaScript(`window.__fixture = ${JSON.stringify(process.env.TEXTMASON_FIXTURE || '/tmp/fx')};\n` + fs.readFileSync(process.env.TEXTMASON_SMOKE, 'utf8')); } catch (e) { result = { fatal: String(e) }; }
      fs.writeSync(1, 'SMOKE_RESULT ' + JSON.stringify(result) + '\n'); if (process.env.TEXTMASON_SMOKE_OUT) fs.writeFileSync(process.env.TEXTMASON_SMOKE_OUT, JSON.stringify(result, null, 2));
      if (process.env.TEXTMASON_SCREENSHOT) { const img = await mainWindow.webContents.capturePage(); fs.writeFileSync(process.env.TEXTMASON_SCREENSHOT, img.toPNG()); }
      app.exit(0);
    }, Number(process.env.TEXTMASON_SMOKE_DELAY || 3000)));
  }
  // @test-hooks:end
}

// @test-hooks:start
// ---- Test-only UAT driver: real OS-level keyboard/mouse input via sendInputEvent (enabled by TEXTMASON_UAT only)
async function runUat(win) {
  const wc = win.webContents; win.show(); win.focus(); wc.focus();
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const MODS = (m = []) => m.map((x) => ({ ctrl: 'control', cmd: 'meta' }[x] || x));
  const api = {
    sleep, exec: (js) => wc.executeJavaScript(js),
    key: async (keyCode, mods = [], wait = 60) => { wc.sendInputEvent({ type: 'keyDown', keyCode, modifiers: MODS(mods) }); const ch = keyCode === 'Enter' ? '\r' : keyCode.length === 1 ? keyCode : null; if (ch && !mods.some((m) => ['ctrl', 'control', 'alt', 'meta', 'cmd'].includes(m))) wc.sendInputEvent({ type: 'char', keyCode: ch, modifiers: MODS(mods) }); wc.sendInputEvent({ type: 'keyUp', keyCode, modifiers: MODS(mods) }); await sleep(wait); },
    type: async (text) => { for (const ch of text) { if (ch === '\n') await api.key('Enter'); else { wc.sendInputEvent({ type: 'keyDown', keyCode: ch }); wc.sendInputEvent({ type: 'char', keyCode: ch }); wc.sendInputEvent({ type: 'keyUp', keyCode: ch }); await sleep(8); } } await sleep(60); },
    move: async (x, y, mods = []) => { wc.sendInputEvent({ type: 'mouseMove', x: Math.round(x), y: Math.round(y), modifiers: MODS(mods) }); await sleep(40); },
    click: async (x, y, mods = [], clickCount = 1) => { const o = { x: Math.round(x), y: Math.round(y), button: 'left', clickCount, modifiers: MODS(mods) }; wc.sendInputEvent({ type: 'mouseMove', ...o }); await sleep(30); wc.sendInputEvent({ type: 'mouseDown', ...o }); wc.sendInputEvent({ type: 'mouseUp', ...o }); await sleep(120); },
    screenshot: async (file) => fs.writeFileSync(file, (await wc.capturePage()).toPNG()),
  };
  let result;
  try { const mod = await import(pathToFileURL(path.resolve(process.env.TEXTMASON_UAT)).href); result = await mod.default(api); } catch (e) { result = { fatal: String(e && e.stack || e) }; }
  if (process.env.TEXTMASON_COVERAGE) { try { const cov = await wc.debugger.sendCommand('Profiler.takePreciseCoverage'); fs.writeFileSync(process.env.TEXTMASON_COVERAGE, JSON.stringify(cov.result.filter((r) => r.url.startsWith(ORIGIN) && !r.url.includes('/vendor/')))); } catch (e) { result.coverageError = String(e); } }
  fs.writeFileSync(process.env.TEXTMASON_SMOKE_OUT || 'uat-result.json', JSON.stringify(result, null, 2));
  app.exit(0);
}

// @test-hooks:end

// ---- IPC with sender validation (TA-11)
function handle(channel, fn) {
  ipcMain.handle(channel, async (event, ...args) => {
    const url = event.senderFrame?.url || '';
    if (!url.startsWith(ORIGIN + '/') || event.senderFrame !== event.sender.mainFrame) throw new Error('Blocked IPC from untrusted frame');
    return fn(...args);
  });
}
const str = (v, name = 'argument') => { if (typeof v !== 'string' || !v) throw new Error(`${name} must be a non-empty string`); return v; };

function registerIpc() {
  // ---- workspace trust (shared by git, debugger, language servers); only main can grant it
  setTrust(createTrust({ file: trustFileFor(userData), showDialog: TEST.trustAnswer ? async () => TEST.trustAnswer === 'trust' : trustDialog(dialog, () => mainWindow) }));
  handle('trust:status', (dir) => getTrust().isTrusted(str(dir)));
  handle('trust:request', (dir, reason) => getTrust().request(str(dir), String(reason ?? '')));
  handle('trust:revoke', (dir) => getTrust().revoke(str(dir)));
  // ---- extensions
  installExtensions({ app, utilityProcess, clipboard, dialog, getWindow: () => mainWindow, trustAnswer: TEST.trustAnswer, handle, emit, userData, getSettings: settings, hostPath: path.join(APP_ROOT, 'src', 'main', 'extHost.mjs') });
  handle('app:info', () => ({ platform: process.platform, version: app.getVersion(), userData, versions: process.versions, argvFiles: argvFiles(process.argv), encodings: ENCODINGS, home: app.getPath('home'), dark: nativeTheme.shouldUseDarkColors }));
  handle('store:get', (name) => stores.get(str(name)));
  handle('store:set', (name, value) => { const v = stores.set(str(name), value); if (name === 'recent') refreshMenu(); if (name === 'settings') gitLocator.invalidate(); return v; });
  handle('store:defaults', (name) => stores.defaults(str(name)));
  handle('store:export', async () => { const r = await dialog.showSaveDialog(mainWindow, { defaultPath: 'textmason-settings-backup.json' }); if (r.canceled) return false; await fsp.writeFile(r.filePath, JSON.stringify(stores.exportAll(), null, 2)); return r.filePath; });
  handle('store:import', async () => { const r = await dialog.showOpenDialog(mainWindow, { filters: [{ name: 'TextMason backup', extensions: ['json'] }] }); if (r.canceled) return false; stores.importAll(JSON.parse(await fsp.readFile(r.filePaths[0], 'utf8'))); return true; });

  handle('fs:read', (p, opts) => files.read(str(p, 'path'), opts));
  handle('fs:readChunk', (id, i) => files.readChunk(id, i));
  handle('fs:write', (p, text, opts) => files.write(str(p, 'path'), String(text), opts));
  handle('fs:writeBegin', () => files.writeBegin());
  handle('fs:writeChunk', (id, t) => files.writeChunk(id, t));
  handle('fs:writeEnd', (id, p, opts) => files.writeEnd(id, str(p), opts));
  handle('fs:stat', (p) => files.stat(str(p)));
  handle('fs:list', (p) => files.list(str(p)));
  handle('fs:readBytes', (p, off, len) => files.readBytes(str(p), Number(off) || 0, Math.min(Number(len) || 65536, 16 * 1024 * 1024)));
  handle('fs:readText', async (p) => { const r = await files.read(str(p), {}); return r.text ?? null; });
  handle('fs:mkdir', (p) => files.mkdir(str(p)));
  handle('fs:createFile', (p) => files.createFile(str(p)));
  handle('fs:rename', (a, b) => files.rename(str(a), str(b)));
  handle('fs:trash', (p) => shell.trashItem(str(p)).then(() => true));
  handle('fs:watch', (paths) => { watcher.setFiles((paths || []).filter((p) => typeof p === 'string')); return true; });
  handle('fs:templates', async () => { const dir = path.join(userData, 'User', 'templates'); await fsp.mkdir(dir, { recursive: true }); if (!(await fsp.readdir(dir)).length) { await fsp.writeFile(path.join(dir, 'HTML page.html'), '<!doctype html>\n<html lang="en">\n<head>\n  <meta charset="utf-8">\n  <title>Untitled</title>\n</head>\n<body>\n\n</body>\n</html>\n'); await fsp.writeFile(path.join(dir, 'Java class.java'), 'public class Untitled {\n\n    public static void main(String[] args) {\n    }\n}\n'); await fsp.writeFile(path.join(dir, 'Python script.py'), '#!/usr/bin/env python3\n"""Description."""\n\n\ndef main():\n    pass\n\n\nif __name__ == "__main__":\n    main()\n'); } return { dir, files: (await fsp.readdir(dir)).map((f) => path.join(dir, f)) }; });
  handle('fs:normalize', (p) => norm(str(p)));

  handle('dialog:open', async (opts = {}) => {
    const r = await dialog.showOpenDialog(mainWindow, { properties: opts.folder ? ['openDirectory'] : ['openFile', 'multiSelections'], defaultPath: opts.defaultPath });
    return r.canceled ? [] : r.filePaths;
  });
  handle('dialog:save', async (opts = {}) => { const r = await dialog.showSaveDialog(mainWindow, { defaultPath: opts.defaultPath }); return r.canceled ? null : r.filePath; });
  handle('dialog:message', async (opts = {}) => (await dialog.showMessageBox(mainWindow, { type: opts.type || 'question', message: String(opts.message || ''), detail: opts.detail, buttons: opts.buttons || ['OK'], defaultId: opts.defaultId ?? 0, cancelId: opts.cancelId ?? (opts.buttons?.length || 1) - 1, noLink: true })).response);

  handle('hotexit:write', (id, data) => hotExit.write(str(id), data));
  handle('hotexit:remove', (id) => hotExit.remove(str(id)));
  handle('hotexit:list', () => hotExit.list());
  handle('hotexit:clearExcept', (ids) => hotExit.clearExcept(ids || []));

  handle('search:start', (query) => { const s = settings(); const t = toIndexer('search', { query: { exclude: s['files.exclude'], useGitignore: s['search.useGitignore'], maxResults: s['search.maxResults'], fallbackEncoding: s['files.fallbackEncoding'], ...query, includeHidden: s['search.includeHidden'] !== false } }, { stream: 'search:event' }); return t.id; });
  handle('search:cancel', (target) => { indexer?.postMessage({ id: 0, op: 'cancel', target }); return true; });
  handle('java.index', (root) => { const t = toIndexer('java.index', { root: str(root), exclude: settings()['java.index.exclude'], cacheFile: path.join(userData, 'java-index-cache.json') }, { stream: 'java:event' }); return t.id; });
  handle('java.update', (file, text) => toIndexer('java.update', { file: str(file), text }).promise);
  handle('java.resolve', (query) => toIndexer('java.resolve', { query }).promise);
  handle('large:open', (file) => { const t = toIndexer('large.open', { file: str(file) }, { stream: 'large:event', keep: true, resolveOn: 'opened' }); return t.promise.then((m) => ({ ...m, doc: t.id })); });
  handle('large:lines', (doc, start, count) => toIndexer('large.lines', { doc, start, count: Math.min(count, 2000) }).promise);
  handle('large:search', (doc, q) => { const t = toIndexer('large.search', { doc, ...q }, { stream: 'large:event' }); return t.id; });
  handle('large:close', (doc) => { indexerWaiters.delete(doc); return toIndexer('large.close', { doc }).promise; });

  handle('fs:compareFolders', (a, b) => compareFolders(str(a), str(b)));
  handle('fs:compareBinary', (a, b) => compareBinary(str(a), str(b)));
  // ---- spell check
  const spell = createSpellService({ store: { get: () => stores.get('spelling'), set: (v) => stores.set('spelling', v) } });
  handle('spell:check', (words) => spell.check(words));
  handle('spell:suggest', (word) => spell.suggest(word));
  handle('spell:add', (word) => spell.add(word));
  handle('git:root', (dir) => git.root(str(dir)));
  handle('git:status', (root) => git.status(str(root)));
  handle('git:show', (root, rev, file, stage) => git.show(str(root), rev, str(file), stage ?? null));
  handle('git:log', (root, file, max) => git.log(str(root), file ? str(file) : null, max));
  handle('git:branches', (root) => git.branches(str(root)));
  handle('git:diffNames', (root, a, b) => git.diffNames(str(root), String(a), String(b)));
  handle('git:stage', (root, list) => git.stage(str(root), Array.isArray(list) ? list.map(String) : []));
  handle('git:unstage', (root, list) => git.unstage(str(root), Array.isArray(list) ? list.map(String) : []));
  // ---- git: named operations only (each validates its arguments); askpass answers are relayed, never stored
  handle('git:op', (name, ...args) => git.op(str(name, 'operation'), ...args));
  handle('git:cancel', (op) => git.cancel(op));
  handle('git:askpassReply', (id, answer) => gitAskpass.reply(id, answer));
  // Which Git TextMason uses: {path, source, version} or {error, hint}. Looks again each time it is asked.
  handle('git:info', async () => {
    gitLocator.invalidate(); const hit = gitLocator.info();
    if (!hit) return { error: 'Git was not found.', hint: gitInstallHint() };
    try { return { ...hit, version: await gitVersion(hit.path) }; } catch (e) { return { ...hit, error: e.message, hint: gitInstallHint() }; }
  });
  // The user picks the Git executable; the renderer keeps it in the git.path setting once it has run.
  handle('git:locate', async () => {
    const r = await dialog.showOpenDialog(mainWindow, { title: 'Locate Git Executable', properties: ['openFile', 'dontAddToRecent'], filters: process.platform === 'win32' ? [{ name: 'git.exe', extensions: ['exe'] }] : [] });
    if (r.canceled || !r.filePaths[0]) return null;
    const file = r.filePaths[0]; return { path: file, source: 'setting', version: await gitVersion(file) }; // the renderer saves git.path
  });
  app.on('will-quit', () => gitAskpass.dispose());
  handle('tool:run', (spec) => tools.run(spec));
  handle('tool:kill', (id) => tools.kill(id));
  handle('tool:filter', (spec) => tools.filter(spec));
  handle('term:create', (opts) => terminals.create(opts));
  handle('term:write', (id, data) => terminals.write(id, String(data)));
  handle('term:kill', (id) => terminals.kill(id));
  handle('term:external', (dir) => openExternalTerminal(dir));
  registerPtyIpc(); // ---- terminal
  registerDebug({ handle, emit, getSettings: settings, onQuit: (fn) => app.on('will-quit', fn), // ---- debug: adapters and debuggees die with the app, or when the renderer crashes or reloads
    onRendererReset: (fn) => app.on('web-contents-created', (_e, wc) => { const mine = () => wc === mainWindow?.webContents; wc.on('render-process-gone', () => mine() && fn()); wc.on('did-start-navigation', (d) => { if (mine() && d.isMainFrame && !d.isSameDocument) fn(); }); }) });
  registerLspIpc(handle, lsp); // ---- lsp

  handle('shell:openExternal', (url) => { if (!/^(https?:|mailto:)/i.test(str(url))) throw new Error('blocked URL scheme'); return shell.openExternal(url); });
  handle('shell:showItem', (p) => { shell.showItemInFolder(str(p)); return true; });
  handle('clipboard:read', () => clipboard.readText());
  handle('clipboard:write', (t) => { clipboard.writeText(String(t)); return true; });
  handle('preview:register', (dir) => { const token = Math.random().toString(36).slice(2, 12); previewRoots.set(token, path.resolve(str(dir))); return token; });

  handle('win:setTitle', (t) => { mainWindow?.setTitle(String(t)); return true; });
  handle('win:fullscreen', () => { mainWindow.setFullScreen(!mainWindow.isFullScreen()); return mainWindow.isFullScreen(); });
  handle('win:alwaysOnTop', () => { mainWindow.setAlwaysOnTop(!mainWindow.isAlwaysOnTop()); return mainWindow.isAlwaysOnTop(); });
  handle('win:print', async (html) => { // TA-22: print whole document rendered to HTML
    const w = new BrowserWindow({ show: false, webPreferences: { sandbox: true, javascript: false } });
    await w.loadURL('data:text/html;charset=utf-8,' + encodeURIComponent(html));
    return new Promise((resolve) => w.webContents.print({}, (ok) => { w.destroy(); resolve(ok); }));
  });
  handle('menu:setKeymap', (keymap) => { currentKeymap = keymap || {}; refreshMenu(); return true; });
  handle('app:notices', async () => { try { return await fsp.readFile(path.join(APP_ROOT, 'THIRD_PARTY_NOTICES.md'), 'utf8'); } catch { return 'THIRD_PARTY_NOTICES.md not found.'; } });
}
let currentKeymap = {};
function refreshMenu() { Menu.setApplicationMenu(buildMenu({ recent: (stores.get('recent').files || []), keymap: currentKeymap })); }

// ---- Lifecycle
app.on('second-instance', (_e, argv, cwd) => {
  if (!mainWindow) return;
  if (mainWindow.isMinimized()) mainWindow.restore(); mainWindow.focus();
  emit('open-files', argvFiles(argv, cwd));
});
app.on('open-file', (e, p) => { e.preventDefault(); if (mainWindow) emit('open-files', [{ path: p }]); else process.argv.push(p); }); // macOS Finder
app.whenReady().then(() => {
  // Deny all permission prompts (TA-11)
  session.defaultSession.setPermissionRequestHandler((_wc, _perm, cb) => cb(false));
  session.defaultSession.setSpellCheckerEnabled(false); // ---- spell check: TextMason's own; Chromium's would download dictionaries from Google (NFR-009)
  registerProtocols(); registerIpc(); refreshMenu(); startIndexer(); createWindow();
  app.on('activate', () => { if (!BrowserWindow.getAllWindows().length) createWindow(); });
});
app.on('web-contents-created', (_e, wc) => { wc.on('will-attach-webview', (ev) => ev.preventDefault()); });
app.on('window-all-closed', () => { terminals.dispose(); ptys.dispose(); /* ---- terminal */ watcher.dispose(); if (process.platform !== 'darwin') app.quit(); });
app.on('before-quit', () => { try { indexer?.kill(); } catch { /* ignore */ } });
// ---- lsp: language servers get shutdown/exit (killed after a short grace period) before the app quits
const lsp = new LspManager({ emit: (e) => emit('lsp:event', e), getSettings: settings });
let lspDisposed = false;
app.on('before-quit', (e) => { if (lspDisposed || !lsp.running()) return; e.preventDefault(); lspDisposed = true; lsp.dispose().finally(() => app.quit()); });
app.on('will-quit', () => ptys.dispose()); // ---- terminal: Cmd+Q on macOS skips window-all-closed
