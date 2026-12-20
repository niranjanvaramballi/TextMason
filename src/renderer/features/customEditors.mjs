// Non-text editors: Hex View (FR-C03), Large File Viewer (FR-B02), Compare (FR-C01/C02), Preview (FR-X05).
import { el, invoke, on, fmtBytes, basename, dirname, escapeHtml, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick, inputBox, toast } from '../ui.mjs';
import { renderMarkdown } from '/core/markdown.mjs';
/** Address of the preview origin for a registered folder (the shell knows the platform's form of the scheme). */
const previewBase = (token) => (window.textmason.previewBase ? window.textmason.previewBase(token) : `textmason-preview://${token}/`);
import * as wb from '../workbench.mjs';
/* global monaco */

// ------------------------------------------------------------------ virtual line view (shared by hex & large)
function virtualView(host, { lineCount, fetchLines, renderLine, gutterWidth = 80 }) {
  const view = el('div', { class: 'vview', tabindex: '0', role: 'document' }); const thumb = el('div', { class: 'thumb' }); const bar = el('div', { class: 'vscroll' }, thumb);
  const wrap = el('div', { style: { flex: 1, position: 'relative', display: 'flex', minHeight: 0 } }, view, bar); host.append(wrap);
  const LH = 20; let top = 1; let total = lineCount; let cur = 1; let cache = new Map(); let pending = null;
  const rows = () => Math.max(1, Math.floor(view.clientHeight / LH));
  async function draw() {
    const n = rows(); const need = []; for (let i = top; i < top + n && i <= total; i++) if (!cache.has(i)) need.push(i);
    if (need.length) { const req = pending = fetchLines(need[0], need[need.length - 1] - need[0] + 1); const lines = await req; if (req !== pending) return; lines.forEach((t, k) => cache.set(need[0] + k, t)); if (cache.size > 20000) cache = new Map([...cache].slice(-5000)); }
    view.innerHTML = '';
    for (let i = top; i < top + n && i <= total; i++) { const row = el('div', { class: 'vline' + (i === cur ? ' cur' : '') }); row.innerHTML = `<span class="ln" style="width:${gutterWidth}px">${renderLine.gutter(i)}</span>` + renderLine.body(cache.get(i) ?? '', i); view.append(row); }
    const frac = total > n ? (top - 1) / (total - n) : 0; const th = Math.max(24, (n / Math.max(total, n)) * bar.clientHeight); thumb.style.height = th + 'px'; thumb.style.top = frac * (bar.clientHeight - th) + 'px';
    api.onScroll?.(top, cur);
  }
  const clamp = (t) => Math.max(1, Math.min(t, Math.max(1, total - rows() + 1)));
  const api = {
    scrollTo(line) { top = clamp(line); draw(); }, reveal(line) { cur = line; if (line < top || line >= top + rows()) top = clamp(line - Math.floor(rows() / 3)); draw(); },
    setTotal(t) { total = Math.max(1, t); draw(); }, invalidate() { cache.clear(); draw(); }, get top() { return top; }, get cur() { return cur; }, onScroll: null, el: view,
  };
  view.addEventListener('wheel', (e) => { e.preventDefault(); api.scrollTo(top + Math.round(e.deltaY / LH) * (e.deltaMode === 1 ? 1 : 1) || top + Math.sign(e.deltaY) * 3); }, { passive: false });
  view.addEventListener('keydown', (e) => {
    const n = rows(); const map = { ArrowDown: 1, ArrowUp: -1, PageDown: n - 1, PageUp: -(n - 1) };
    if (map[e.key]) { e.preventDefault(); api.reveal(Math.max(1, Math.min(total, cur + map[e.key]))); }
    if (e.key === 'Home' && e.ctrlKey) { e.preventDefault(); api.reveal(1); } if (e.key === 'End' && e.ctrlKey) { e.preventDefault(); api.reveal(total); }
  });
  view.addEventListener('click', (e) => { const r = view.getBoundingClientRect(); cur = top + Math.floor((e.clientY - r.top) / LH); draw(); });
  let drag = null;
  thumb.addEventListener('mousedown', (e) => { e.preventDefault(); drag = { y: e.clientY, top }; });
  addEventListener('mousemove', (e) => { if (!drag) return; const n = rows(); const span = bar.clientHeight - thumb.clientHeight; if (span <= 0) return; api.scrollTo(Math.round(drag.top + ((e.clientY - drag.y) / span) * (total - n))); });
  addEventListener('mouseup', () => { drag = null; });
  bar.addEventListener('mousedown', (e) => { if (e.target !== bar) return; const r = bar.getBoundingClientRect(); api.scrollTo(Math.round(((e.clientY - r.top) / r.height) * total)); });
  new ResizeObserver(() => draw()).observe(view);
  draw(); return api;
}

// ------------------------------------------------------------------ Hex view
function mountHex({ doc, group, host }) {
  const BYTES = 16; const total = Math.ceil(Math.max(doc.diskSize, 1) / BYTES);
  const offInput = el('input', { class: 'input mono', placeholder: 'Go to offset (hex 0x… or decimal)', style: { width: '220px' } });
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'Hex View'), el('span', { class: 'muted' }, `${basename(doc.path)} · ${fmtBytes(doc.diskSize)} · read-only`), offInput, el('span', { style: { flex: 1 } }), el('button', { class: 'btn small', onclick: () => openAsText(doc) }, 'Open as Text')));
  const hex = (n, w) => n.toString(16).toUpperCase().padStart(w, '0');
  const v = virtualView(host, {
    lineCount: total, gutterWidth: 96,
    fetchLines: async (start, count) => { const bytes = await invoke('fs:readBytes', doc.path, (start - 1) * BYTES, count * BYTES); const out = []; for (let i = 0; i < count; i++) out.push(bytes.slice(i * BYTES, (i + 1) * BYTES)); return out; },
    renderLine: { gutter: (i) => hex((i - 1) * BYTES, 8), body: (b) => { if (!b || !b.length) return ''; let h = '', a = ''; for (let k = 0; k < BYTES; k++) { h += k < b.length ? hex(b[k], 2) + (k === 7 ? '  ' : ' ') : '   '; a += k < b.length ? (b[k] >= 32 && b[k] < 127 ? String.fromCharCode(b[k]) : '·') : ''; } return `<span class="hexb">${h}</span><span class="hexa">${escapeHtml(a)}</span>`; } },
  });
  offInput.addEventListener('keydown', (e) => { if (e.key !== 'Enter') return; const s = offInput.value.trim(); const off = /^0x/i.test(s) ? parseInt(s, 16) : /[a-f]/i.test(s) ? parseInt(s, 16) : parseInt(s, 10); if (!isNaN(off)) { v.reveal(Math.floor(off / BYTES) + 1); v.el.focus(); } e.stopPropagation(); });
  group.custom = { dispose() {}, gotoLine: () => offInput.focus(), refresh: () => v.invalidate() };
  v.el.focus();
}
async function openAsText(doc) {
  const gi = wb.groups.findIndex((g) => g.tabs.includes(doc.id));
  const t = await wb.openPath(doc.path, { force: true }); if (!t) return;
  await wb.closeDoc(doc.id, gi, { force: true }); wb.showDoc(t.id, gi);
}

// ------------------------------------------------------------------ Large File Viewer
async function mountLarge({ doc, group, host, position, seq }) {
  // CR-U10: open the file in the indexer once per document and reuse it on later tab switches
  let info = doc.largeInfo;
  if (!info) {
    info = await invoke('large:open', doc.path);
    if (info.type === 'error') { if (group.mountSeq === seq) host.append(el('div', { class: 'pad' }, 'Cannot open: ' + info.message)); return; }
    if (!wb.docs.has(doc.id)) { invoke('large:close', info.doc); return; } // closed while opening
    doc.largeInfo = info; doc.largeId = info.doc; if (earlyIndexed.has(info.doc)) { doc.largeLines = earlyIndexed.get(info.doc); earlyIndexed.delete(info.doc); }
  }
  if (group.mountSeq !== seq || group.active !== doc.id) return; // the user moved on while we were opening
  const progress = el('div', { class: 'progress', style: { width: '0%' } });
  const status = el('span', { class: 'muted' }, `${fmtBytes(info.size)} · ${info.encoding} · indexing lines…`);
  const goto = el('input', { class: 'input mono', placeholder: 'Go to line', style: { width: '120px' } });
  const find = el('input', { class: 'input', placeholder: 'Search (Enter)', style: { width: '220px' } });
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'Large File Viewer'), status, goto, find, el('span', { style: { flex: 1 } }), el('span', { class: 'muted small' }, 'Read-only, memory-bounded view')), progress);
  let total = doc.largeLines || info.estimatedLines; let indexed = !!doc.largeLines; let estimated = !indexed;
  if (indexed) status.textContent = `${fmtBytes(info.size)} · ${info.encoding} · ${total.toLocaleString()} lines`;
  const v = virtualView(host, {
    lineCount: total, gutterWidth: 90,
    fetchLines: async (start, count) => { const r = await invoke('large:lines', info.doc, start, count); estimated = r.estimated; return r.lines || []; },
    renderLine: { gutter: (i) => (estimated && !indexed ? '~' : '') + i, body: (t) => escapeHtml(t) },
  });
  const off = on('large:event', (m) => {
    if (m.id !== info.doc) return;
    if (m.type === 'progress') { progress.style.width = (m.bytes / m.size * 100).toFixed(1) + '%'; status.textContent = `${fmtBytes(info.size)} · ${info.encoding} · indexing… ${m.lines.toLocaleString()} lines`; }
    if (m.type === 'indexed') { indexed = true; total = m.lines; doc.largeLines = m.lines; v.setTotal(total); v.invalidate(); progress.style.width = '0%'; status.textContent = `${fmtBytes(info.size)} · ${info.encoding} · ${total.toLocaleString()} lines`; }
  });
  goto.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter' && +goto.value > 0) { v.reveal(Math.min(+goto.value, total)); v.el.focus(); } });
  find.addEventListener('keydown', async (e) => {
    e.stopPropagation(); if (e.key !== 'Enter' || !find.value) return;
    const { results, addResultFile, showPanel } = await import('./panel.mjs');
    results.clear(); showPanel('results'); results.header(`Searching “${find.value}” in ${basename(doc.path)}…`);
    const sid = await invoke('large:search', info.doc, { query: find.value, isRegex: false, matchCase: false });
    const off2 = on('large:event', (m) => { if (m.id !== sid || m.type !== 'done') return; off2(); results.clear(); results.header(`${m.hits.length} hit(s)${m.truncated ? ' (first 1000)' : ''}`); addResultFile(doc.path, m.hits.map((h) => ({ line: h.line, column: 1, length: 0, text: h.text, offsetInText: 0 })), { onClick: (h) => { wb.showDoc(doc.id); setTimeout(() => wb.activeGroup().custom?.reveal(h.line), 50); } }); });
  });
  group.custom = { dispose() { off(); }, gotoLine: () => goto.focus(), reveal: (l) => v.reveal(l), refresh: () => {} };
  if (position?.lineNumber) v.reveal(position.lineNumber);
  v.el.focus();
}
emitter.on('doc:closed', (d) => { if (d.largeId) invoke('large:close', d.largeId); });

// ------------------------------------------------------------------ Preview (Markdown / HTML)
async function mountPreview({ doc, group, host }) {
  const src = wb.docs.get(doc.sourceId);
  if (!src) { host.append(el('div', { class: 'pad muted' }, 'Source document closed.')); return; }
  const token = src.path ? await invoke('preview:register', dirname(src.path)) : null;
  const isHtml = /html?$/.test(src.language) || /\.html?$/i.test(src.path || '');
  const frame = el('iframe', { class: 'preview-frame', title: 'Preview', sandbox: isHtml ? 'allow-scripts' : '', referrerpolicy: 'no-referrer' });
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'Preview'), el('span', { class: 'muted' }, src.displayName + (isHtml ? ' · refreshes on save' : ' · live')), el('span', { style: { flex: 1 } }), src.path ? el('button', { class: 'btn small', onclick: () => invoke('shell:openExternal', 'file://' + src.path).catch(() => toast('Open the file from your file manager to use an external browser.', 'info')) }, 'Open in browser') : null), frame);
  const base = token ? previewBase(token) : '';
  const render = () => {
    if (isHtml && src.path) { frame.src = `${previewBase(token)}${encodeURIComponent(basename(src.path))}?t=${Date.now()}`; return; }
    const body = renderMarkdown(src.model.getValue());
    frame.srcdoc = `<!doctype html><html><head><meta charset="utf-8">${base ? `<base href="${base}">` : ''}<style>body{font:15px/1.6 system-ui,sans-serif;max-width:860px;margin:24px auto;padding:0 24px;color:#222}pre{background:#f5f3ef;padding:12px;border-radius:6px;overflow:auto}code{font-family:Consolas,Menlo,monospace;background:#f5f3ef;padding:1px 4px;border-radius:3px}pre code{padding:0;background:none}table{border-collapse:collapse}td,th{border:1px solid #ddd;padding:4px 8px}blockquote{border-left:3px solid #e8743b;margin:0;padding-left:12px;color:#555}img{max-width:100%}h1,h2{border-bottom:1px solid #eee;padding-bottom:4px}</style></head><body>${body}</body></html>`;
  };
  render();
  const live = debounce(render, 250);
  const offs = [emitter.on('doc:changed', (d) => { if (d === src && !isHtml) live(); }), emitter.on('doc:saved', (d) => { if (d === src) render(); })];
  group.custom = { dispose() { offs.forEach((o) => o()); } };
}

const earlyIndexed = new Map();
export function installCustomEditors() {
  // Indexing can finish before invoke('large:open') returns the id; remember results for ids no document has yet.
  on('large:event', (m) => {
    if (m.type !== 'indexed') return;
    let known = false; for (const d of wb.docs.values()) if (d.largeId === m.id) { d.largeLines = m.lines; known = true; }
    if (!known) { earlyIndexed.set(m.id, m.lines); if (earlyIndexed.size > 16) earlyIndexed.delete(earlyIndexed.keys().next().value); }
  });
  emitter.on('custom:mount', (ctx) => {
    const k = ctx.doc.kind;
    if (k === 'hex') mountHex(ctx); else if (k === 'large') mountLarge(ctx); else if (k === 'preview') mountPreview(ctx);
  });
  emitter.on('custom:gotoLine', () => wb.activeGroup().custom?.gotoLine?.());
  emitter.on('custom:refresh', (d) => { const g = wb.groups.find((x) => x.active === d.id); g?.custom?.refresh?.(); });
  const R = (id, title, run, category = 'View') => registry.register(id, { title, run, category });
  R('view.hex', 'Toggle Hex View', async () => {
    const d = wb.activeDoc(); if (!d?.path) return toast('Hex view needs a file on disk.', 'err');
    if (d.kind === 'hex') return openAsText(d);
    if (d.dirty) toast('Hex view shows the file as saved on disk.', 'info');
    const st = await invoke('fs:stat', d.path); const h = new wb.Doc({ kind: 'hex', path: d.path, diskSize: st.size, title: basename(d.path) }); wb.showDoc(h.id);
  });
  R('view.preview', 'Open Preview to the Side', async () => {
    const d = wb.activeDoc(); if (!d || d.kind !== 'text') return;
    if (!/markdown|html/.test(d.language) && !/\.(md|markdown|html?)$/i.test(d.path || '')) return toast('Preview supports Markdown and HTML documents.', 'err');
    const p = new wb.Doc({ kind: 'preview', sourceId: d.id, title: 'Preview: ' + d.displayName }); if (wb.groups.length < 2) wb.createGroup(); wb.showDoc(p.id, 1); wb.focusGroup(0);
  });
}
