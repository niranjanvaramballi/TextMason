// Run and Debug (Debug Adapter Protocol): breakpoints in the glyph margin, the Run and Debug side bar view,
// the floating debug toolbar, the Debug Console panel tab and hover evaluation. Adapters run in the main
// process (src/main/debug.mjs); this module talks to them over the debug:* channels.
import { el, icon, invoke, on, basename, dirname, joinPath, samePath, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick, inputBox, toast, contextMenu, formDialog } from '../ui.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { showPanel } from './panel.mjs';
import { parseLaunchJson, LAUNCH_TEMPLATES, launchFileText } from '/core/dapProtocol.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const SVG = (d) => `<svg class="i" viewBox="0 0 24 24" aria-hidden="true">${d}</svg>`;
const ICONS = {
  continue: SVG('<path d="M5 5v14"/><path d="M9 5v14l10-7z"/>'), pause: SVG('<path d="M8 5v14M16 5v14"/>'),
  stepOver: SVG('<path d="M4 13a8 8 0 0 1 15-3"/><path d="M20 5v5h-5"/><circle cx="12" cy="18" r="2"/>'),
  stepInto: SVG('<path d="M12 3v11M7 9l5 5 5-5"/><circle cx="12" cy="19" r="2"/>'), stepOut: SVG('<path d="M12 15V4M7 9l5-5 5 5"/><circle cx="12" cy="19" r="2"/>'),
  restart: SVG('<path d="M20 11a8 8 0 1 0-2.3 5.7M20 4v7h-7"/>'), stop: SVG('<rect x="6" y="6" width="12" height="12" rx="1"/>'),
};

const D = {
  bps: new Map(), // file path -> [{ line, enabled, condition, hitCondition, logMessage, verified, id }]
  fnBps: [], exFilters: null, knownFilters: [], watches: [], lastConfig: '',
  sessions: new Map(), // id -> { info, threads, frames: Map(threadId -> frames), stoppedThread }
  current: null, frame: null, history: [], collapsed: new Set(), expanded: new Set(),
};
export const debugState = D;

const errText = (e) => String(e?.message || e).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
const req = (command, args = {}, id = D.current) => invoke('debug:request', id, command, args);
const cur = () => D.sessions.get(D.current);

// ------------------------------------------------------------------ persistence
const save = debounce(() => invoke('store:set', 'debug', {
  breakpoints: Object.fromEntries([...D.bps].map(([p, list]) => [p, list.map(({ line, enabled, condition, hitCondition, logMessage }) => ({ line, enabled, condition, hitCondition, logMessage }))])),
  functionBreakpoints: D.fnBps, exceptionFilters: D.exFilters, watches: D.watches, lastConfig: D.lastConfig,
}), 300);
async function load() {
  const s = await invoke('store:get', 'debug');
  for (const [p, list] of Object.entries(s.breakpoints || {})) if (Array.isArray(list) && list.length) D.bps.set(p, list.filter((b) => b.line >= 1).map((b) => ({ ...b, enabled: b.enabled !== false })));
  Object.assign(D, { fnBps: s.functionBreakpoints || [], exFilters: s.exceptionFilters ?? null, watches: s.watches || [], lastConfig: s.lastConfig || '' });
}

// ------------------------------------------------------------------ breakpoints
const keyOf = (p) => [...D.bps.keys()].find((k) => samePath(k, p)) || p;
export const breakpointsOf = (p) => D.bps.get(keyOf(p)) || [];
const wire = ({ line, condition, hitCondition, logMessage }) => ({ line, condition, hitCondition, logMessage });
const enabledMap = () => Object.fromEntries([...D.bps].map(([p, list]) => [p, list.filter((b) => b.enabled).map(wire)]));
const fnWire = () => D.fnBps.filter((b) => b.enabled !== false).map(({ name, condition }) => ({ name, condition }));

function changed(path, { send = true } = {}) {
  const k = keyOf(path); const list = (D.bps.get(k) || []).sort((a, b) => a.line - b.line);
  if (!list.length) D.bps.delete(k);
  for (const d of wb.docs.values()) if (d.path && samePath(d.path, k)) renderDecos(d);
  save(); refreshView('debug');
  if (send) invoke('debug:setBreakpoints', k, list.filter((b) => b.enabled).map(wire)).catch((e) => consoleOut(errText(e) + '\n', 'err'));
}
export function toggleBreakpoint(path, line) {
  const k = keyOf(path); const list = D.bps.get(k) || [];
  const i = list.findIndex((b) => b.line === line);
  if (i >= 0) list.splice(i, 1); else list.push({ line, enabled: true });
  D.bps.set(k, list); changed(k);
}
export function updateBreakpoint(path, line, patch) {
  const k = keyOf(path); const list = D.bps.get(k) || [];
  let b = list.find((x) => x.line === line);
  if (!b) { b = { line, enabled: true }; list.push(b); D.bps.set(k, list); }
  Object.assign(b, patch, { verified: undefined }); changed(k);
}
async function editBreakpoint(path, line) {
  const b = breakpointsOf(path).find((x) => x.line === line) || {};
  const r = await formDialog(`Breakpoint — ${basename(path)}:${line}`, [
    { id: 'condition', label: 'Condition (stop only when this expression is true)', value: b.condition || '' },
    { id: 'hitCondition', label: 'Hit count (e.g. 5 or >= 5, as the adapter supports)', value: b.hitCondition || '' },
    { id: 'logMessage', label: 'Log message (makes a logpoint; {expression} is interpolated)', value: b.logMessage || '' },
    { id: 'enabled', type: 'checkbox', label: 'Enabled', value: b.enabled !== false },
  ], { okLabel: 'Save' });
  if (r) updateBreakpoint(path, line, { condition: r.condition.trim(), hitCondition: r.hitCondition.trim(), logMessage: r.logMessage.trim(), enabled: r.enabled });
}
function breakpointMenu(path, line, x, y) {
  const b = breakpointsOf(path).find((v) => v.line === line);
  contextMenu(x, y, b ? [
    { label: 'Remove Breakpoint', run: () => toggleBreakpoint(path, line) },
    { label: 'Edit Breakpoint…', run: () => editBreakpoint(path, line) },
    { label: b.enabled ? 'Disable Breakpoint' : 'Enable Breakpoint', run: () => updateBreakpoint(path, line, { enabled: !b.enabled }) },
  ] : [
    { label: 'Add Breakpoint', run: () => toggleBreakpoint(path, line) },
    { label: 'Add Conditional Breakpoint…', run: () => editBreakpoint(path, line) },
    { label: 'Add Logpoint…', run: async () => { const m = await inputBox({ placeholder: 'Log message, e.g. x = {x}' }); if (m) updateBreakpoint(path, line, { logMessage: m }); } },
  ]);
}
function onBreakpointResults(path, results) {
  const list = breakpointsOf(path).filter((b) => b.enabled);
  results.forEach((r, i) => { const b = list[i]; if (!b) return; b.verified = r.verified; b.id = r.id; if (r.line && r.line !== b.line && !list.some((o) => o.line === r.line)) b.line = r.line; });
  changed(path, { send: false });
}
function onBreakpointChanged(bp) {
  for (const [p, list] of D.bps) { const b = list.find((x) => x.id != null && x.id === bp.id); if (b) { b.verified = bp.verified; if (bp.line) b.line = bp.line; changed(p, { send: false }); return; } }
}

// ---- glyph margin decorations, kept on the right line while the user edits
const decos = new Map(); // docId -> decoration ids, in breakpoint order
const bpClass = (b) => 'tm-bp' + (!b.enabled ? ' tm-bp-off' : b.logMessage ? ' tm-bp-log' : b.condition || b.hitCondition ? ' tm-bp-cond' : b.verified === false ? ' tm-bp-unverified' : '');
/** Markdown code block that untrusted text cannot break out of: the fence is longer than any backtick run inside. */
export const codeBlock = (text) => { const fence = '`'.repeat(Math.max(3, ...(text.match(/`+/g) || []).map((r) => r.length + 1))); return `${fence}\n${text}\n${fence}`; };
const bpHover = (b) => codeBlock([b.logMessage ? `Logpoint: ${b.logMessage}` : 'Breakpoint', b.condition && `when ${b.condition}`, b.hitCondition && `hit count ${b.hitCondition}`, !b.enabled && '(disabled)', b.verified === false && '(not verified by the debugger)'].filter(Boolean).join(' '));
function renderDecos(doc) {
  if (!doc.model || doc.model.isDisposed()) return;
  const list = doc.path ? breakpointsOf(doc.path) : [];
  decos.set(doc.id, doc.model.deltaDecorations(decos.get(doc.id) || [], list.map((b) => ({ range: new monaco.Range(b.line, 1, b.line, 1), options: { glyphMarginClassName: bpClass(b), glyphMarginHoverMessage: { value: bpHover(b) }, stickiness: 1 } }))));
}
function trackLines(doc) {
  const ids = decos.get(doc.id); if (!ids?.length || !doc.path) return;
  const list = breakpointsOf(doc.path); let moved = false;
  ids.forEach((id, i) => { const r = doc.model.getDecorationRange(id); if (r && list[i] && list[i].line !== r.startLineNumber) { list[i].line = r.startLineNumber; moved = true; } });
  if (!moved) return;
  const seen = new Set(); D.bps.set(keyOf(doc.path), list.filter((b) => !seen.has(b.line) && seen.add(b.line)));
  changed(doc.path, { send: false });
}

function hookEditor(g) {
  const glyph = (e) => e.target.type === monaco.editor.MouseTargetType.GUTTER_GLYPH_MARGIN;
  g.editor.onMouseDown((e) => {
    if (!glyph(e) || e.event.rightButton || e.event.ctrlKey || e.event.metaKey) return; // Ctrl+click is the bookmark gutter
    const d = wb.docs.get(g.active); if (!d?.path) { toast('Save the file to set breakpoints in it.', 'info'); return; }
    toggleBreakpoint(d.path, e.target.position.lineNumber);
  });
  g.editor.onContextMenu((e) => {
    if (!glyph(e)) return; const d = wb.docs.get(g.active); if (!d?.path) return;
    breakpointMenu(d.path, e.target.position.lineNumber, e.event.posx, e.event.posy);
  });
}

// ------------------------------------------------------------------ current line
let lineDeco = { model: null, ids: [] };
function showCurrentLine(model, line) {
  clearCurrentLine(); if (!model) return;
  lineDeco = { model, ids: model.deltaDecorations([], [{ range: new monaco.Range(line, 1, line, 1), options: { isWholeLine: true, className: 'tm-debug-line', glyphMarginClassName: 'tm-debug-arrow', stickiness: 1 } }]) };
}
function clearCurrentLine() { if (lineDeco.model && !lineDeco.model.isDisposed()) lineDeco.model.deltaDecorations(lineDeco.ids, []); lineDeco = { model: null, ids: [] }; }
function clearFrame() { D.frame = null; clearCurrentLine(); refreshView('debug'); }

// ------------------------------------------------------------------ launch configurations
const launchPath = () => joinPath(joinPath(state.folder, '.textmason'), 'launch.json');
export async function loadConfigs() {
  if (!state.folder) return [];
  const p = launchPath(); if (!(await invoke('fs:stat', p)).exists) return [];
  const open = wb.findDocByPath(p); // unsaved edits in an open launch.json count
  try { return parseLaunchJson(open?.model ? open.model.getValue() : await invoke('fs:readText', p)); } catch (e) { toast(e.message, 'err', { timeout: 8000 }); return []; }
}
async function pickTemplate(presetsOnly = false) {
  const lang = wb.activeDoc()?.language;
  const guess = { python: 'Python', javascript: 'Node', typescript: 'Node', go: 'Go', c: 'lldb', cpp: 'lldb', rust: 'lldb', csharp: '.NET', java: 'Java' }[lang];
  const items = LAUNCH_TEMPLATES.filter((t) => !presetsOnly || !t.config.adapter).map((t) => ({ label: t.label, description: t.detail, t }));
  if (guess) items.sort((a, b) => b.label.includes(guess) - a.label.includes(guess));
  return (await quickPick(items, { placeholder: presetsOnly ? 'Debug the open file with' : 'Create a launch configuration' }))?.t;
}
/** Adds a template to .textmason/launch.json (creating it) and returns the new configuration. */
export async function createLaunchConfiguration(config = null) {
  if (!state.folder) { toast('Open a folder to keep launch configurations in .textmason/launch.json.', 'info'); return null; }
  const cfg = config || (await pickTemplate())?.config; if (!cfg) return null;
  const p = launchPath();
  if (!(await invoke('fs:stat', p)).exists) {
    await invoke('fs:mkdir', dirname(p));
    await invoke('fs:write', p, launchFileText([cfg]), { encoding: 'utf8', eol: 'LF' });
    return cfg;
  }
  const doc = await wb.openAndShow(p); if (!doc?.model) return null;
  const text = doc.model.getValue(); const end = text.lastIndexOf(']');
  const empty = /\[\s*$/.test(text.slice(0, end));
  const block = (empty ? '\n' : ',\n') + JSON.stringify(cfg, null, 2).replace(/^/gm, '    ') + '\n  ';
  const at = doc.model.getPositionAt(empty ? end : text.slice(0, end).trimEnd().length);
  doc.model.pushEditOperations([], [{ range: new monaco.Range(at.lineNumber, at.column, at.lineNumber, at.column), text: block }], () => null);
  await wb.saveDoc(doc);
  return cfg;
}
async function openLaunch() {
  if (!state.folder) return toast('Open a folder to keep launch configurations in .textmason/launch.json.', 'info');
  if (!(await invoke('fs:stat', launchPath())).exists) { if (!(await createLaunchConfiguration())) return; }
  wb.openAndShow(launchPath());
}

// ------------------------------------------------------------------ sessions
/** Starts a launch.json configuration by name (folder open) or a built-in preset for the open file (no folder).
 * Main reads launch.json itself and asks the user to trust the folder before running anything it names. */
export async function startDebugging(name = null) {
  const file = wb.activeDoc()?.path || '';
  let target;
  if (state.folder) {
    let cfg = null;
    const configs = await loadConfigs();
    cfg = configs.find((c) => c.name === (name || D.lastConfig)) || (configs.length === 1 ? configs[0] : null);
    if (!cfg && configs.length) cfg = (await quickPick(configs.map((c) => ({ label: c.name, description: c.type, c })), { placeholder: 'Select a launch configuration' }))?.c;
    if (!cfg && !configs.length) cfg = await createLaunchConfiguration();
    if (!cfg) return null;
    const open = wb.findDocByPath(launchPath()); if (open?.dirty) await wb.saveDoc(open);
    D.lastConfig = cfg.name; save(); target = { name: cfg.name };
  } else {
    const t = await pickTemplate(true); if (!t) return null;
    target = { preset: t.label };
  }
  showConsole(); consoleOut(`Starting "${target.name || target.preset}"…\n`, 'meta');
  try {
    return await invoke('debug:start', { ...target, folder: state.folder || (file ? dirname(file) : ''), file, breakpoints: enabledMap(), functionBreakpoints: fnWire(), exceptionFilters: D.exFilters || [] });
  } catch (e) { const m = errText(e); consoleOut(m + '\n', 'err'); toast('Debugging failed: ' + m, 'err', { timeout: 8000 }); return null; }
}
const topSessions = () => [...D.sessions.values()].filter((s) => s.info.parent == null);
const stopAll = () => Promise.all(topSessions().map((s) => invoke('debug:stop', s.info.id)));

function onSession(info) {
  if (info.state === 'ended') {
    D.sessions.delete(info.id);
    if (D.current === info.id) { D.current = [...D.sessions.keys()].pop() ?? null; clearFrame(); }
    consoleOut(`Session "${info.name}" ended.\n`, 'meta');
  } else {
    const s = D.sessions.get(info.id) || { threads: [], frames: new Map(), stoppedThread: null };
    s.info = info; D.sessions.set(info.id, s);
    if (D.current == null || !D.sessions.has(D.current)) D.current = info.id;
    const filters = info.capabilities?.exceptionBreakpointFilters;
    if (filters?.length) {
      D.knownFilters = filters;
      if (D.exFilters == null) { D.exFilters = filters.filter((f) => f.default).map((f) => f.filter); save(); invoke('debug:setExceptionFilters', D.exFilters); }
    }
    if (info.state === 'running') { s.frames.clear(); if (D.current === info.id) clearFrame(); }
  }
  updateChrome();
}
async function onStopped(id, body) {
  const s = D.sessions.get(id); if (!s) return;
  D.current = id; s.stoppedThread = body.threadId ?? s.stoppedThread;
  try { s.threads = (await req('threads', {}, id)).threads || []; } catch { s.threads = []; }
  const tid = s.stoppedThread ?? s.threads[0]?.id; s.stoppedThread = tid;
  if (body.reason === 'exception') consoleOut(`Paused on exception${body.text ? ': ' + body.text : ''}${body.description ? ' — ' + body.description : ''}\n`, 'err');
  if (tid != null) {
    const frames = await framesOf(s, id, tid);
    const top = frames.find((f) => f.source?.path || f.source?.sourceReference) || frames[0];
    if (top) await focusFrame(id, top);
  }
  updateChrome();
}
async function framesOf(s, id, tid) {
  try { const r = await req('stackTrace', { threadId: tid, startFrame: 0, levels: 100 }, id); s.frames.set(tid, r.stackFrames || []); } catch { s.frames.set(tid, []); }
  return s.frames.get(tid);
}
const sourceDocs = new Map();
async function focusFrame(id, frame) {
  D.current = id; D.frame = frame;
  let doc = null; const src = frame.source || {};
  const pos = { lineNumber: frame.line || 1, column: frame.column || 1 };
  if (src.path && (await invoke('fs:stat', src.path)).exists) doc = await wb.openAndShow(src.path, { position: pos, focus: false });
  else if (src.sourceReference) {
    const key = `${id}:${src.sourceReference}`; doc = sourceDocs.get(key);
    if (!doc || !wb.docs.has(doc.id)) {
      try { const r = await req('source', { source: src, sourceReference: src.sourceReference }, id); doc = wb.newUntitled({ text: r.content || '', title: src.name || 'source', language: r.mimeType?.includes('javascript') ? 'javascript' : null }); doc.readOnly = true; doc.savedAlt = doc.model.getAlternativeVersionId(); sourceDocs.set(key, doc); } catch { doc = null; }
    }
    if (doc) wb.showDoc(doc.id, undefined, { position: pos, focus: false });
  }
  showCurrentLine(doc?.model, pos.lineNumber);
  refreshView('debug');
}

function onDebugEvent(m) {
  if (m.kind === 'session') return onSession(m.info);
  if (m.kind === 'breakpoints') return onBreakpointResults(m.path, m.breakpoints);
  const b = m.body || {};
  if (m.event === 'output') { if (b.category !== 'telemetry' && b.output) consoleOut(b.output, b.category); }
  else if (m.event === 'stopped') onStopped(m.session, b);
  else if (m.event === 'continued') { if (m.session === D.current) clearFrame(); }
  else if (m.event === 'thread') { const s = D.sessions.get(m.session); if (s && b.reason === 'exited') s.threads = s.threads.filter((t) => t.id !== b.threadId); refreshView('debug'); }
  else if (m.event === 'exited') consoleOut(`Process exited with code ${b.exitCode}.\n`, 'meta');
  else if (m.event === 'breakpoint' && b.breakpoint) onBreakpointChanged(b.breakpoint);
}

// ------------------------------------------------------------------ execution control
const stoppedThread = () => { const s = cur(); return s?.info.state === 'stopped' ? s.stoppedThread : null; };
async function exec(command) {
  const tid = stoppedThread(); if (tid == null) return;
  try { await req(command, { threadId: tid }); } catch (e) { consoleOut(errText(e) + '\n', 'err'); }
}
async function pause() {
  const s = cur(); if (!s) return;
  if (!s.threads.length) try { s.threads = (await req('threads')).threads || []; } catch { /* adapter decides */ }
  req('pause', { threadId: s.threads[0]?.id ?? 1 }).catch((e) => consoleOut(errText(e) + '\n', 'err'));
}
const continueOrPause = () => (!D.sessions.size ? startDebugging() : stoppedThread() != null ? exec('continue') : pause());
async function restart() { const s = cur(); if (!s) return startDebugging(); showConsole(); try { await invoke('debug:restart', s.info.id); } catch (e) { toast('Restart failed: ' + errText(e), 'err'); } }

// ------------------------------------------------------------------ Debug Console
let con = null; const CONSOLE_MAX = 5000;
export function consoleOut(text, category = 'stdout') {
  if (!con) return;
  const at = con.out.scrollTop + con.out.clientHeight >= con.out.scrollHeight - 4;
  const kind = category === 'stderr' ? 'err' : category === 'console' || category === 'important' || category === 'meta' ? 'meta' : '';
  // Adapters send partial lines: the first part continues an unfinished line (bounded); the console keeps CONSOLE_MAX lines.
  const parts = text.split('\n').slice(-CONSOLE_MAX - 1);
  parts.forEach((part, i) => {
    const end = i === parts.length - 1; if (end && part === '') return;
    const last = con.out.lastElementChild;
    if (i === 0 && last?.dataset.partial === kind + '|' && last.textContent.length < 64 * 1024) last.append(part);
    else con.out.append(el('div', { class: 'output-line mono ' + kind }, part || ' '));
    con.out.lastElementChild.dataset.partial = end ? kind + '|' : '';
  });
  while (con.out.childElementCount > CONSOLE_MAX) con.out.firstElementChild.remove();
  if (at) con.out.scrollTop = con.out.scrollHeight;
}
function showConsole() {
  if (!con) return;
  showPanel('debug-console'); // unknown to panel.mjs: hides its own tabs
  con.btn.classList.add('active'); con.view.classList.add('active');
}
export async function evaluateInConsole(expression) {
  consoleOut(`› ${expression}\n`, 'meta');
  if (!D.current) { consoleOut('No debug session is running.\n', 'stderr'); return null; }
  try {
    const r = await req('evaluate', { expression, frameId: D.frame?.id, context: 'repl' });
    if (r.variablesReference) { const box = el('div', { class: 'dbg-tree' }); con.out.append(box); varNode(box, { name: '', value: r.result, variablesReference: r.variablesReference }, 0, null, 'repl:' + Date.now()); } else consoleOut(r.result + '\n');
    refreshView('debug');
    return r.result;
  } catch (e) { consoleOut(errText(e) + '\n', 'stderr'); return null; }
}
function installConsole() {
  const out = el('div', { class: 'dbg-console-out' });
  const input = el('input', { class: 'input mono', placeholder: 'Evaluate an expression in the current frame (Enter). ↑/↓ for history.', spellcheck: 'false', 'aria-label': 'Debug Console input' });
  let hi = 0;
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && input.value.trim()) { const v = input.value; D.history.push(v); hi = D.history.length; input.value = ''; evaluateInConsole(v); }
    else if (e.key === 'ArrowUp') { if (hi > 0) input.value = D.history[--hi]; e.preventDefault(); }
    else if (e.key === 'ArrowDown') { hi = Math.min(hi + 1, D.history.length); input.value = D.history[hi] ?? ''; e.preventDefault(); }
  });
  const view = el('div', { class: 'pview flex', role: 'tabpanel', 'data-panel': 'debug-console' },
    el('div', { class: 'ctoolbar' }, el('span', { class: 'muted small' }, 'Debug Console'), el('span', { style: { flex: 1 } }), el('button', { class: 'icon-btn', title: 'Clear Console', html: icon('trash', 'sm'), onclick: () => { out.innerHTML = ''; } })),
    out, el('div', { class: 'dbg-repl' }, el('span', { class: 'muted' }, '›'), input));
  const btn = el('button', { class: 'ptab', role: 'tab', onclick: () => { showConsole(); input.focus(); } }, 'Debug Console');
  const bar = document.getElementById('panel-tabs'); bar.insertBefore(btn, bar.querySelector('.spacer'));
  document.getElementById('panel-body').append(view);
  bar.addEventListener('click', (e) => { const t = e.target.closest('.ptab'); if (t && t !== btn) { btn.classList.remove('active'); view.classList.remove('active'); } });
  con = { out, input, view, btn };
}

// ------------------------------------------------------------------ hover
/** The dotted expression under the mouse, ending at the hovered identifier ("a.b" when hovering b in a.b.c).
 * A caret just after an identifier (keyboard-triggered hover) counts as on it. */
export function expressionAt(line, column) {
  for (const col of [column, column - 1]) {
    const re = /[A-Za-z_$][\w$]*(?:(?:\.|->)[A-Za-z_$][\w$]*)*/g; let m;
    while ((m = re.exec(line))) {
      const start = m.index; const end = start + m[0].length;
      if (col - 1 < start || col - 1 >= end) continue;
      const cut = m[0].slice(col - 1 - start).search(/[^\w$]/);
      const text = cut < 0 ? m[0] : m[0].slice(0, col - 1 - start + cut);
      return { text, start: start + 1, end: start + 1 + text.length };
    }
  }
  return null;
}
function installHover() {
  monaco.languages.registerHoverProvider('*', {
    provideHover: async (model, pos) => {
      if (!D.frame || cur()?.info.state !== 'stopped') return null;
      const x = expressionAt(model.getLineContent(pos.lineNumber), pos.column); if (!x) return null;
      try {
        const r = await req('evaluate', { expression: x.text, frameId: D.frame.id, context: 'hover' });
        return { range: new monaco.Range(pos.lineNumber, x.start, pos.lineNumber, x.end), contents: [{ value: codeBlock(`${x.text} = ${r.result}`.slice(0, 2000)) }] };
      } catch { return null; }
    },
  });
}

// ------------------------------------------------------------------ Run and Debug view
let renderSeq = 0;
function section(body, id, title, actions, fill) {
  const open = !D.collapsed.has(id);
  const head = el('div', { class: 'section-h', 'data-section': id, onclick: () => { open ? D.collapsed.add(id) : D.collapsed.delete(id); refreshView('debug'); } }, el('span', { class: 'twisty' }, open ? '▾' : '▸'), el('span', { class: 't' }, title),
    ...actions.map((a) => el('button', { class: 'icon-btn', title: a.title, 'aria-label': a.title, html: icon(a.icon, 'sm'), onclick: (e) => { e.stopPropagation(); a.run(); } })));
  const box = el('div', { class: 'dbg-sec', 'data-section-body': id });
  body.append(head, box);
  if (open) fill(box);
}
function varNode(box, v, depth, parentRef, key) {
  const row = el('div', { class: 'row-item dbg-var', style: { paddingLeft: 6 + depth * 12 + 'px' }, title: v.type ? `${v.name}: ${v.type}` : v.name },
    el('span', { class: 'twisty' }, v.variablesReference ? '▸' : ''), v.name ? el('span', { class: 'dbg-name' }, v.name + (v.value != null ? ':' : '')) : null, el('span', { class: 'dbg-val' }, v.value ?? ''));
  const kids = el('div'); box.append(row, kids);
  const expand = async () => {
    row.firstChild.textContent = '▾'; D.expanded.add(key); D.expanded.delete('!' + key);
    try { const r = await req('variables', { variablesReference: v.variablesReference }); kids.innerHTML = ''; for (const c of r.variables || []) varNode(kids, c, depth + 1, v.variablesReference, key + '/' + c.name); } catch (e) { kids.append(el('div', { class: 'pad err small' }, errText(e))); }
  };
  row.addEventListener('click', () => { if (!v.variablesReference) return; if (D.expanded.has(key)) { D.expanded.delete(key); D.expanded.add('!' + key); kids.innerHTML = ''; row.firstChild.textContent = '▸'; } else expand(); });
  const setValue = async () => {
    const value = await inputBox({ placeholder: `New value for ${v.name}`, value: v.value }); if (value == null) return;
    try { await req('setVariable', { variablesReference: parentRef, name: v.name, value }); refreshView('debug'); } catch (e) { toast('Set value failed: ' + errText(e), 'err'); }
  };
  const canSet = parentRef != null && cur()?.info.capabilities?.supportsSetVariable;
  if (canSet) row.addEventListener('dblclick', setValue);
  row.addEventListener('contextmenu', (e) => { e.preventDefault(); contextMenu(e.clientX, e.clientY, [...(canSet ? [{ label: 'Set Value…', run: setValue }] : []), { label: 'Copy Value', run: () => invoke('clipboard:write', String(v.value ?? '')) }, ...(v.evaluateName ? [{ label: 'Add to Watch', run: () => addWatch(v.evaluateName) }] : [])]); });
  if (v.variablesReference && D.expanded.has(key)) expand();
}
function addWatch(expr) { if (!expr) return; D.watches.push(expr); save(); refreshView('debug'); }

function renderStack(box) {
  if (!D.sessions.size) { box.append(el('div', { class: 'pad muted small' }, 'Not debugging.')); return; }
  for (const s of D.sessions.values()) {
    box.append(el('div', { class: 'row-item dbg-session' + (s.info.id === D.current ? ' selected' : ''), onclick: () => { D.current = s.info.id; refreshView('debug'); } }, el('span', { class: 'label' }, s.info.name), el('span', { class: 'desc' }, s.info.state)));
    for (const t of s.threads) {
      const frames = s.frames.get(t.id);
      box.append(el('div', { class: 'row-item', style: { paddingLeft: '18px' }, onclick: async () => { if (s.info.state === 'stopped') { await framesOf(s, s.info.id, t.id); s.stoppedThread = t.id; refreshView('debug'); } } }, el('span', { class: 'label' }, t.name), el('span', { class: 'desc' }, frames ? 'paused' : s.info.state === 'stopped' ? '' : 'running')));
      for (const f of frames || []) {
        const sel = D.frame && D.frame.id === f.id && D.current === s.info.id;
        box.append(el('div', { class: 'row-item dbg-frame' + (sel ? ' selected' : ''), style: { paddingLeft: '30px' }, title: f.source?.path || f.name, onclick: () => focusFrame(s.info.id, f) }, el('span', { class: 'label' }, f.name), el('span', { class: 'desc' }, f.source ? `${f.source.name || basename(f.source.path || '')}:${f.line}` : '')));
      }
    }
  }
}
async function renderVariables(box, seq) {
  if (!D.frame) { box.append(el('div', { class: 'pad muted small' }, D.sessions.size ? 'Running. Variables show while paused.' : 'Not debugging.')); return; }
  let scopes = [];
  try { scopes = (await req('scopes', { frameId: D.frame.id })).scopes || []; } catch (e) { box.append(el('div', { class: 'pad err small' }, errText(e))); return; }
  if (seq !== renderSeq) return;
  for (const sc of scopes) {
    const key = `scope:${sc.name}`;
    if (!sc.expensive && !D.expanded.has('!' + key)) D.expanded.add(key);
    varNode(box, { name: sc.name, value: null, variablesReference: sc.variablesReference }, 0, null, key);
  }
}
async function renderWatch(box, seq) {
  if (!D.watches.length) { box.append(el('div', { class: 'pad muted small' }, 'No watch expressions.')); return; }
  for (const [i, expr] of D.watches.entries()) {
    let value = '—'; let ref = 0;
    if (D.frame) { try { const r = await req('evaluate', { expression: expr, frameId: D.frame.id, context: 'watch' }); value = r.result; ref = r.variablesReference; } catch (e) { value = errText(e); } }
    if (seq !== renderSeq) return;
    const wrap = el('div', { class: 'dbg-watch' }); box.append(wrap);
    varNode(wrap, { name: expr, value, variablesReference: ref }, 0, null, 'watch:' + expr);
    wrap.firstChild.append(el('button', { class: 'icon-btn', title: 'Remove Expression', html: icon('close', 'sm'), onclick: (e) => { e.stopPropagation(); D.watches.splice(i, 1); save(); refreshView('debug'); } }));
  }
}
function renderBreakpoints(box) {
  for (const f of D.knownFilters) {
    const on = (D.exFilters || []).includes(f.filter);
    box.append(el('label', { class: 'row-item check', title: f.description || f.label }, el('input', { type: 'checkbox', checked: on, onchange: (e) => { const set = new Set(D.exFilters || []); e.target.checked ? set.add(f.filter) : set.delete(f.filter); D.exFilters = [...set]; save(); invoke('debug:setExceptionFilters', D.exFilters); } }), el('span', { class: 'label' }, f.label)));
  }
  for (const [i, b] of D.fnBps.entries()) {
    box.append(el('div', { class: 'row-item' }, el('input', { type: 'checkbox', checked: b.enabled !== false, onchange: (e) => { b.enabled = e.target.checked; save(); invoke('debug:setFunctionBreakpoints', fnWire()); } }), el('span', { class: 'label' }, 'ƒ ' + b.name),
      el('button', { class: 'icon-btn', title: 'Remove', html: icon('close', 'sm'), onclick: () => { D.fnBps.splice(i, 1); save(); invoke('debug:setFunctionBreakpoints', fnWire()); refreshView('debug'); } })));
  }
  for (const [p, list] of D.bps) for (const b of list) {
    const row = el('div', { class: 'row-item dbg-bp' + (b.verified === false ? ' unverified' : ''), title: p, onclick: () => wb.openAndShow(p, { position: { lineNumber: b.line, column: 1 } }) },
      el('input', { type: 'checkbox', checked: b.enabled, onclick: (e) => e.stopPropagation(), onchange: (e) => updateBreakpoint(p, b.line, { enabled: e.target.checked }) }),
      el('span', { class: 'label' }, `${basename(p)}:${b.line}`), el('span', { class: 'desc' }, b.logMessage ? `log: ${b.logMessage}` : b.condition || b.hitCondition || ''),
      el('button', { class: 'icon-btn', title: 'Remove Breakpoint', html: icon('close', 'sm'), onclick: (e) => { e.stopPropagation(); toggleBreakpoint(p, b.line); } }));
    row.addEventListener('contextmenu', (e) => { e.preventDefault(); breakpointMenu(p, b.line, e.clientX, e.clientY); });
    box.append(row);
  }
  if (!box.childElementCount) box.append(el('div', { class: 'pad muted small' }, 'Click the glyph margin left of the line numbers (or press F9) to add a breakpoint.'));
}
async function renderView(body) {
  const seq = ++renderSeq;
  const select = el('select', { class: 'input dbg-config', 'aria-label': 'Launch configuration', onchange: (e) => { if (e.target.value === '\0add') { createLaunchConfiguration().then((c) => { if (c) { D.lastConfig = c.name; save(); } refreshView('debug'); }); return; } D.lastConfig = e.target.value; save(); } });
  body.append(el('div', { class: 'dbg-bar' }, el('button', { class: 'btn primary small dbg-start', title: 'Start Debugging (F5)', onclick: () => startDebugging() }, '▶ Run'), select,
    el('button', { class: 'icon-btn', title: 'Open launch.json', 'aria-label': 'Open launch.json', html: icon('settings', 'sm'), onclick: openLaunch })));
  const configs = await loadConfigs(); if (seq !== renderSeq) return;
  for (const c of configs) select.append(el('option', { value: c.name, selected: c.name === D.lastConfig }, c.name));
  select.append(el('option', { value: '\0add', selected: !configs.length }, 'Add Configuration…'));
  section(body, 'stack', 'Call Stack', [], renderStack);
  section(body, 'variables', 'Variables', [], (box) => renderVariables(box, seq));
  section(body, 'watch', 'Watch', [{ icon: 'plus', title: 'Add Expression', run: async () => addWatch(await inputBox({ placeholder: 'Expression to watch' })) }], (box) => renderWatch(box, seq));
  section(body, 'breakpoints', 'Breakpoints', [{ icon: 'plus', title: 'Add Function Breakpoint', run: () => registry.run('debug.addFunctionBreakpoint') }, { icon: 'trash', title: 'Remove All Breakpoints', run: () => registry.run('debug.removeAllBreakpoints') }], renderBreakpoints);
}

// ------------------------------------------------------------------ toolbar + status bar
let toolbar = null; let statusItem = null;
function updateChrome() {
  const active = D.sessions.size > 0; const s = cur(); const stopped = s?.info.state === 'stopped';
  document.body.classList.toggle('debugging', active);
  toolbar.hidden = !active;
  const cont = toolbar.querySelector('[data-cmd="debug.continue"]');
  cont.innerHTML = stopped ? ICONS.continue : ICONS.pause; cont.title = stopped ? 'Continue (F5)' : 'Pause (F5)';
  toolbar.querySelectorAll('[data-step]').forEach((b) => { b.disabled = !stopped; });
  statusItem.style.display = active ? '' : 'none';
  statusItem.textContent = s ? `⏵ ${s.info.name}${stopped ? ' (paused)' : ''}` : '';
  refreshView('debug');
}
function installToolbar() {
  const b = (cmd, title, svg, step = false) => el('button', { class: 'icon-btn', 'data-cmd': cmd, 'data-step': step || null, title, 'aria-label': title, html: svg, onclick: () => registry.run(cmd, undefined, { source: 'ui' }) });
  toolbar = el('div', { class: 'debug-toolbar', role: 'toolbar', 'aria-label': 'Debug', hidden: true },
    b('debug.continue', 'Continue (F5)', ICONS.continue), b('debug.stepOver', 'Step Over (F10)', ICONS.stepOver, true), b('debug.stepInto', 'Step Into (F11)', ICONS.stepInto, true), b('debug.stepOut', 'Step Out (Shift+F11)', ICONS.stepOut, true),
    b('debug.restart', 'Restart (Ctrl+Shift+F5)', ICONS.restart), b('debug.stop', 'Stop (Shift+F5)', ICONS.stop));
  document.getElementById('main').append(toolbar);
  statusItem = el('div', { class: 'sb click dbg-status', title: 'Debugging — show Run and Debug', role: 'button', style: { display: 'none' }, onclick: () => import('../app.mjs').then((a) => a.revealView('debug')) });
  document.getElementById('statusbar').prepend(statusItem);
}

// ------------------------------------------------------------------ install
export async function installDebug() {
  installConsole(); installToolbar(); installHover();
  registerView('debug', 'Run and Debug', renderView);
  for (const g of wb.groups) hookEditor(g);
  emitter.on('group:created', hookEditor);
  emitter.on('doc:opened', renderDecos);
  emitter.on('doc:modelReplaced', (d) => { decos.delete(d.id); renderDecos(d); });
  emitter.on('doc:closed', (d) => decos.delete(d.id));
  emitter.on('doc:changed', trackLines);
  emitter.on('doc:saved', (d) => { if (d.path && breakpointsOf(d.path).length && D.sessions.size) changed(d.path); });
  emitter.on('folder', () => refreshView('debug'));
  on('debug:event', onDebugEvent);
  addEventListener('beforeunload', () => { stopAll(); });

  const R = (id, title, run) => registry.register(id, { title, run, category: 'Debug' });
  R('debug.start', 'Start Debugging', () => startDebugging());
  R('debug.selectAndStart', 'Select and Start Debugging…', async () => { const cs = await loadConfigs(); const p = await quickPick([...cs.map((c) => ({ label: c.name, description: c.type, c })), { label: 'Add Configuration…', add: true }]); if (p) startDebugging(p.add ? (await createLaunchConfiguration())?.name : p.c.name); });
  R('debug.continue', 'Continue / Pause', continueOrPause);
  R('debug.pause', 'Pause', pause);
  R('debug.stepOver', 'Step Over', () => exec('next'));
  R('debug.stepInto', 'Step Into', () => (stoppedThread() != null ? exec('stepIn') : registry.run('view.fullscreen'))); // F11 is full screen unless paused in the debugger
  R('debug.stepOut', 'Step Out', () => exec('stepOut'));
  R('debug.restart', 'Restart Debugging', restart);
  R('debug.stop', 'Stop Debugging', stopAll);
  R('debug.toggleBreakpoint', 'Toggle Breakpoint', () => { const d = wb.activeDoc(); const ed = wb.activeEditor(); if (!d?.path || ed?.getModel() !== d.model) return; toggleBreakpoint(d.path, ed.getPosition().lineNumber); });
  R('debug.editBreakpoint', 'Edit Breakpoint (Condition, Hit Count, Logpoint)…', () => { const d = wb.activeDoc(); const ed = wb.activeEditor(); if (d?.path && ed?.getModel() === d.model) editBreakpoint(d.path, ed.getPosition().lineNumber); });
  R('debug.removeAllBreakpoints', 'Remove All Breakpoints', () => { for (const p of [...D.bps.keys()]) { D.bps.set(p, []); changed(p); } });
  R('debug.addFunctionBreakpoint', 'Add Function Breakpoint…', async () => { const name = await inputBox({ placeholder: 'Function name' }); if (!name) return; D.fnBps.push({ name, enabled: true }); save(); invoke('debug:setFunctionBreakpoints', fnWire()); refreshView('debug'); });
  R('debug.addWatch', 'Add Watch Expression…', async () => { const sel = wb.activeEditor()?.getModel() && wb.activeEditor().getModel().getValueInRange(wb.activeEditor().getSelection()); addWatch(await inputBox({ placeholder: 'Expression to watch', value: sel || '' })); });
  R('debug.addConfiguration', 'Create Launch Configuration…', async () => { const c = await createLaunchConfiguration(); if (c && state.folder) { D.lastConfig = c.name; save(); wb.openAndShow(launchPath()); } });
  R('debug.openLaunch', 'Open launch.json', openLaunch);
  R('debug.console', 'Show Debug Console', () => { showConsole(); con.input.focus(); });
  R('debug.evaluate', 'Evaluate in Debug Console…', async () => { const v = await inputBox({ placeholder: 'Expression' }); if (v) { showConsole(); evaluateInConsole(v); } });

  await load();
  for (const d of wb.docs.values()) renderDecos(d);
  invoke('debug:setFunctionBreakpoints', fnWire());
  if (D.exFilters) invoke('debug:setExceptionFilters', D.exFilters);
}
