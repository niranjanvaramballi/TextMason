// Status bar (FR-V08, FR-V12): position, selection, encoding, EOL, language, indentation, modes.
import { state, emitter } from '../state.mjs';
import { el, fmtBytes } from '../util.mjs';
import { registry, displayKey } from '../commands.mjs';
import * as wb from '../workbench.mjs';

export function installStatusbar() {
  const bar = document.getElementById('statusbar');
  const item = (cls, title, cmd) => { const n = el('div', { class: 'sb' + (cmd ? ' click' : '') + (cls ? ' ' + cls : ''), title: title || '', role: cmd ? 'button' : null, tabindex: cmd ? '0' : null }); if (cmd) n.addEventListener('click', () => registry.run(cmd, undefined, { source: 'ui' })); return n; };
  const S = {
    folder: item('', 'Workspace folder', 'view.explorer'), git: item('', 'Git branch — open Source Control', 'view.git'), java: item('', 'Java symbol index', 'java.reindex'), chord: item('flag', ''), rec: item('rec', 'Macro recording — click to stop', 'macro.toggleRecording'),
    spacer: el('div', { class: 'spacer' }),
    lossy: item('warn', 'File did not decode cleanly', 'file.reopenWithEncoding'), tail: item('flag', 'Follow mode', 'view.tail'), block: item('flag', 'Block select mode', 'edit.toggleBlockSelect'), sync: item('flag', 'Synchronized scrolling', 'view.syncScroll'),
    pos: item('', 'Go to line', 'nav.gotoLine'), sel: item('', 'Selection'), indent: item('', 'Indentation', 'file.changeIndent'), enc: item('', 'Encoding — click to reopen/save with another encoding', 'statusbar.encoding'),
    eol: item('', 'End of line sequence', 'file.changeEol'), lang: item('', 'Language mode', 'lang.change'), ovr: item('', 'Insert/Overtype', 'edit.toggleOvertype'), zoom: item('', 'Zoom', 'view.zoomReset'), ro: item('', 'Read-only', 'file.toggleReadOnly'),
  };
  Object.values(S).forEach((n) => bar.append(n));
  registry.register('statusbar.encoding', { title: 'Encoding…', run: async () => { const { quickPick } = await import('../ui.mjs'); const p = await quickPick([{ label: 'Reopen with Encoding', c: 'file.reopenWithEncoding' }, { label: 'Save with Encoding', c: 'file.saveWithEncoding' }]); if (p) registry.run(p.c); } });
  const show = (n, text, on = true) => { n.textContent = text; n.style.display = on && text ? '' : 'none'; };
  function update() {
    const d = wb.activeDoc(); const ed = wb.activeEditor(); const m = ed?.getModel();
    show(S.folder, state.folder ? '⌂ ' + state.folder.split(/[\\/]/).pop() : '', !!state.folder);
    show(S.java, state.javaIndexing ? 'Java: indexing…' : state.javaIndexed ? `Java: ${state.javaIndexed} files` : '', !!(state.javaIndexing || state.javaIndexed));
    show(S.chord, state.pendingChord ? displayKey(state.pendingChord) + ' …' : '', !!state.pendingChord);
    show(S.rec, '● REC', state.recording);
    show(S.git, state.gitBranch ? '⎇ ' + state.gitBranch : '', !!state.gitBranch);
    show(S.block, 'BLOCK', state.blockSelect); show(S.sync, 'SYNC', state.syncScroll); show(S.tail, 'FOLLOW', !!d?.tail);
    show(S.lossy, '⚠ lossy decode', d && d.kind === 'text' && !d.lossless);
    show(S.ro, '🔒 Read-only', !!d?.readOnly);
    if (d && d.kind === 'text' && m) {
      const p = ed.getPosition() || { lineNumber: 1, column: 1 }; const sels = ed.getSelections() || [];
      show(S.pos, `Ln ${p.lineNumber}, Col ${p.column}`);
      const selChars = sels.reduce((a, s) => a + m.getValueLengthInRange(s), 0); const selLines = sels.reduce((a, s) => a + (s.isEmpty() ? 0 : s.endLineNumber - s.startLineNumber + 1), 0);
      show(S.sel, sels.length > 1 ? `${sels.length} selections (${selChars} chars)` : selChars ? `${selChars} selected${selLines > 1 ? `, ${selLines} lines` : ''}` : '', sels.length > 1 || selChars > 0);
      const o = m.getOptions(); show(S.indent, o.insertSpaces ? `Spaces: ${o.indentSize}` : `Tab Size: ${o.tabSize}`);
      show(S.enc, encLabel(d.encoding)); show(S.eol, d.eol);
      const l = monaco.languages.getLanguages().find((x) => x.id === m.getLanguageId()); show(S.lang, (l?.aliases?.[0]) || m.getLanguageId());
      show(S.ovr, state.overtype ? 'OVR' : 'INS');
    } else {
      for (const n of [S.sel, S.indent, S.enc, S.eol, S.lang, S.ovr]) show(n, '', false);
      show(S.pos, d ? (d.kind === 'hex' ? `Hex view · ${fmtBytes(d.diskSize)}` : d.kind === 'large' ? `Large file viewer · ${fmtBytes(d.diskSize)}` : d.kind === 'diff' ? 'Compare' : d.kind === 'preview' ? 'Preview' : '') : '', !!d);
    }
    show(S.zoom, state.zoom ? `Zoom ${state.zoom > 0 ? '+' : ''}${state.zoom}` : '', !!state.zoom);
  }
  /* global monaco */
  const encLabel = (e) => ({ utf8: 'UTF-8', utf8bom: 'UTF-8 BOM', utf16le: 'UTF-16 LE', utf16be: 'UTF-16 BE' }[e] || (e || '').replace(/^windows/, 'Windows-').replace(/^iso8859/, 'ISO-8859-').toUpperCase());
  let tmr = 0; const schedule = () => { clearTimeout(tmr); tmr = setTimeout(update, 16); };
  for (const ev of ['active', 'cursor', 'selection', 'status', 'doc:saved', 'doc:dirty', 'folder', 'settings']) emitter.on(ev, schedule);
  update();
}
