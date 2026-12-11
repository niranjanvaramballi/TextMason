// Bookmarks (FR-ED15) and visible end-of-line markers (FR-ED23).
import { registry } from '../commands.mjs';
import { inputBox, toast } from '../ui.mjs';
import { state, emitter } from '../state.mjs';
import { invoke } from '../util.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const BM = { isWholeLine: true, glyphMarginClassName: 'textmason-bookmark-glyph', className: 'textmason-bookmark-line', stickiness: 1, overviewRuler: { color: '#e8743b', position: 4 }, minimap: { color: '#e8743b', position: 1 }, glyphMarginHoverMessage: { value: 'Bookmark' } };
const collections = new Map(); // docId -> IEditorDecorationsCollection-like {ids, model}

function col(doc) { if (!collections.has(doc.id)) collections.set(doc.id, { ids: [] }); return collections.get(doc.id); }
export function bookmarkedLines(doc) {
  const c = collections.get(doc.id); if (!c || !doc.model) return [];
  return [...new Set(c.ids.map((id) => doc.model.getDecorationRange(id)?.startLineNumber).filter(Boolean))].sort((a, b) => a - b);
}
export function setBookmarks(doc, lines) {
  const c = col(doc); const uniq = [...new Set(lines)].filter((l) => l >= 1 && l <= doc.model.getLineCount());
  c.ids = doc.model.deltaDecorations(c.ids, uniq.map((l) => ({ range: new monaco.Range(l, 1, l, 1), options: BM })));
  emitter.emit('bookmarks', doc);
}
const cur = () => { const d = wb.activeDoc(); const ed = wb.activeEditor(); return d?.model && ed?.getModel() === d.model ? { d, ed, m: d.model } : null; };

export function installBookmarks() {
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Bookmarks' });
  R('bookmark.toggle', 'Toggle Bookmark', () => { const c = cur(); if (!c) return; const lines = new Set(bookmarkedLines(c.d)); const sels = c.ed.getSelections(); for (const s of sels) { const l = s.positionLineNumber; lines.has(l) ? lines.delete(l) : lines.add(l); } setBookmarks(c.d, [...lines]); });
  const go = (dir) => () => { const c = cur(); if (!c) return; const lines = bookmarkedLines(c.d); if (!lines.length) return toast('No bookmarks', 'info', { timeout: 1200 }); const l = c.ed.getPosition().lineNumber; const t = dir > 0 ? lines.find((x) => x > l) ?? lines[0] : [...lines].reverse().find((x) => x < l) ?? lines[lines.length - 1]; c.ed.setPosition({ lineNumber: t, column: 1 }); c.ed.revealLineInCenter(t); };
  R('bookmark.next', 'Next Bookmark', go(1)); R('bookmark.prev', 'Previous Bookmark', go(-1));
  R('bookmark.clear', 'Clear All Bookmarks', () => { const c = cur(); if (c) setBookmarks(c.d, []); });
  R('bookmark.markMatching', 'Bookmark Lines Matching…', async () => { const c = cur(); if (!c) return; const v = await inputBox({ placeholder: 'Regular expression (prefix with "text:" for a plain substring)' }); if (!v) return; let re; try { re = v.startsWith('text:') ? new RegExp(v.slice(5).replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'i') : new RegExp(v); } catch (e) { return toast(e.message, 'err'); } const add = c.m.getLinesContent().map((t, i) => (re.test(t) ? i + 1 : 0)).filter(Boolean); setBookmarks(c.d, [...bookmarkedLines(c.d), ...add]); toast(`Bookmarked ${add.length} line(s)`, 'ok', { timeout: 1800 }); });
  R('bookmark.inverse', 'Inverse Bookmarks', () => { const c = cur(); if (!c) return; const set = new Set(bookmarkedLines(c.d)); const all = []; for (let i = 1; i <= c.m.getLineCount(); i++) if (!set.has(i)) all.push(i); setBookmarks(c.d, all); });
  const linesText = (c, lines) => lines.map((l) => c.m.getLineContent(l)).join(c.m.getEOL());
  const removeLines = (c, lines) => { // one undo step
    const sorted = [...lines].sort((a, b) => b - a); const n = c.m.getLineCount();
    const edits = sorted.map((l) => (l < n ? { range: new monaco.Range(l, 1, l + 1, 1), text: '' } : l > 1 ? { range: new monaco.Range(l - 1, c.m.getLineMaxColumn(l - 1), l, c.m.getLineMaxColumn(l)), text: '' } : { range: new monaco.Range(1, 1, 1, c.m.getLineMaxColumn(1)), text: '' }));
    c.m.pushStackElement(); c.ed.executeEdits('textmason-bookmarks', edits); c.m.pushStackElement();
  };
  R('bookmark.copyLines', 'Copy Bookmarked Lines', async () => { const c = cur(); if (!c) return; const l = bookmarkedLines(c.d); await invoke('clipboard:write', linesText(c, l)); toast(`Copied ${l.length} line(s)`, 'ok', { timeout: 1500 }); });
  R('bookmark.cutLines', 'Cut Bookmarked Lines', async () => { const c = cur(); if (!c) return; const l = bookmarkedLines(c.d); if (!l.length) return; await invoke('clipboard:write', linesText(c, l)); removeLines(c, l); setBookmarks(c.d, []); });
  R('bookmark.deleteLines', 'Delete Bookmarked Lines', () => { const c = cur(); if (!c) return; const l = bookmarkedLines(c.d); if (!l.length) return; removeLines(c, l); setBookmarks(c.d, []); toast(`Deleted ${l.length} line(s)`, 'ok', { timeout: 1500 }); });
  R('bookmark.deleteUnmarked', 'Delete Unmarked Lines', () => { const c = cur(); if (!c) return; const set = new Set(bookmarkedLines(c.d)); const un = []; for (let i = 1; i <= c.m.getLineCount(); i++) if (!set.has(i)) un.push(i); removeLines(c, un); });
  // Ctrl+click in the gutter toggles a bookmark (---- debug: a plain click toggles a breakpoint)
  emitter.on('group:created', (g) => g.editor.onMouseDown((e) => {
    if (e.target.type !== monaco.editor.MouseTargetType.GUTTER_GLYPH_MARGIN || !(e.event.ctrlKey || e.event.metaKey)) return;
    const d = wb.docs.get(g.active); if (!d?.model) return; const l = e.target.position.lineNumber; const s = new Set(bookmarkedLines(d)); s.has(l) ? s.delete(l) : s.add(l); setBookmarks(d, [...s]);
  }));
  emitter.on('doc:modelReplaced', (d) => collections.delete(d.id));
  emitter.on('doc:closed', (d) => collections.delete(d.id));
  installEolMarkers();
}

// ---- EOL markers on visible lines only (TA-19)
function installEolMarkers() {
  const perGroup = new Map();
  const refresh = (g) => {
    const old = perGroup.get(g) || [];
    const m = g.editor.getModel(); const d = wb.docs.get(g.active);
    if (!m || !state.settings['editor.showEol'] || !d) { perGroup.set(g, g.editor.deltaDecorations(old, [])); return; }
    const cls = d.eol === 'CRLF' ? 'textmason-eol-crlf' : d.eol === 'CR' ? 'textmason-eol-cr' : 'textmason-eol-lf';
    const decos = [];
    for (const r of g.editor.getVisibleRanges()) for (let l = r.startLineNumber; l <= Math.min(r.endLineNumber, m.getLineCount() - 1); l++) { const c = m.getLineMaxColumn(l); decos.push({ range: new monaco.Range(l, c, l, c), options: { afterContentClassName: cls } }); }
    perGroup.set(g, g.editor.deltaDecorations(old, decos));
  };
  let tmr = 0; const all = () => { clearTimeout(tmr); tmr = setTimeout(() => wb.groups.forEach(refresh), 16); };
  for (const ev of ['scroll', 'active', 'settings', 'doc:changed']) emitter.on(ev, all);
}
