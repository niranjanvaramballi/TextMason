// End-to-end smoke test executed inside the renderer (TEXTMASON_SMOKE). Expects fixtures in TEXTMASON_FIXTURE (/tmp/fx by default).
(async () => {
  const FX = window.__fixture || '/tmp/fx'; const sep = window.textmason.platform === 'win32' ? '\\' : '/'; const P = (...a) => [FX, ...a].join(sep);
  const errors = []; const origErr = console.error; console.error = (...a) => { errors.push(a.map(String).join(' ')); origErr(...a); };
  window.addEventListener('error', (e) => errors.push('uncaught: ' + e.message));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const until = async (fn, ms = 8000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { try { const v = await fn(); if (v) return v; } catch { /* retry */ } await sleep(100); } return false; };
  const a = await import('/app.mjs'); const wb = a.wb; const { registry } = await import('/commands.mjs'); const { state } = await import('/state.mjs');
  const results = {}; const check = async (name, fn) => { console.log('CHECK ' + name); try { const r = await fn(); results[name] = r === true ? 'PASS' : 'FAIL ' + JSON.stringify(r); } catch (e) { results[name] = 'ERROR ' + (e.stack || e).toString().slice(0, 300); } };
  const run = (id, args) => registry.run(id, args);
  const ed = () => wb.activeEditor(); const doc = () => wb.activeDoc();

  await check('commands registered (>170)', () => registry.list().length > 170 || registry.list().length);
  await check('open folder + java index', async () => { await a.openFolder(FX); return !!(await until(() => state.javaIndexed >= 5 && !state.javaIndexing, 15000)) || { indexed: state.javaIndexed }; });

  await check('FR-L07 ctrl+click class (controller -> service)', async () => {
    await wb.openAndShow(P('src', 'main', 'java', 'com', 'acme', 'web', 'OrderController.java'));
    const m = ed().getModel(); const off = m.getValue().indexOf('OrderService service'); const pos = m.getPositionAt(off + 2);
    ed().setPosition(pos); ed().focus(); await run('editor.action.revealDefinition');
    return !!(await until(() => doc()?.path?.endsWith('OrderService.java'))) && ed().getPosition().lineNumber === 6 || { path: doc()?.path, line: ed().getPosition()?.lineNumber };
  });
  await check('FR-L07 member via field type (repo.save -> interface method)', async () => {
    const m = ed().getModel(); const off = m.getValue().indexOf('repo.save') + 6; ed().setPosition(m.getPositionAt(off)); await run('editor.action.revealDefinition');
    return !!(await until(() => doc()?.path?.endsWith('OrderRepository.java'))) && ed().getPosition().lineNumber === 6 || { path: doc()?.path, line: ed().getPosition()?.lineNumber };
  });
  await check('FR-L07 static member Util.log', async () => {
    await run('nav.back'); await until(() => doc()?.path?.endsWith('OrderService.java'));
    const m = ed().getModel(); const off = m.getValue().indexOf('Util.log') + 6; ed().setPosition(m.getPositionAt(off)); await run('editor.action.revealDefinition');
    return !!(await until(() => doc()?.path?.endsWith('Util.java'))) && ed().getPosition().lineNumber === 4 || { path: doc()?.path, line: ed().getPosition()?.lineNumber };
  });
  await check('FR-ED14 navigate back (Alt+Left) twice', async () => { await run('nav.back'); await sleep(300); await run('nav.back'); return !!(await until(() => doc()?.path?.endsWith('OrderController.java'))) || doc()?.path; });

  await check('FR-T02 sort lines', async () => { const d = wb.newUntitled({ text: 'pear\napple\nfig' }); wb.showDoc(d.id); await run('text.sortAsc'); return d.model.getValue() === 'apple\nfig\npear' || d.model.getValue(); });
  await check('FR-T01 uppercase selection + undo is single step', async () => { const m = ed().getModel(); ed().setSelection(m.getFullModelRange()); await run('text.upper'); const v = m.getValue(); await run('edit.undo'); return v === 'APPLE\nFIG\nPEAR' && m.getValue() === 'apple\nfig\npear' || [v, m.getValue()]; });
  await check('FR-ED15 bookmark matching + delete bookmarked lines', async () => {
    const { setBookmarks, bookmarkedLines } = await import('/features/bookmarks.mjs');
    const d = wb.newUntitled({ text: 'ok 1\nERROR a\nok 2\nERROR b\nok 3' }); wb.showDoc(d.id);
    setBookmarks(d, d.model.getLinesContent().map((l, i) => (/ERROR/.test(l) ? i + 1 : 0)).filter(Boolean));
    const marked = bookmarkedLines(d).join(','); await run('bookmark.deleteLines');
    return marked === '2,4' && d.model.getValue() === 'ok 1\nok 2\nok 3' || [marked, d.model.getValue()];
  });
  await check('FR-M01 macro play to end of file', async () => {
    const kb = await import('/features/keyboard.mjs'); const d = wb.newUntitled({ text: 'a\nb\nc\n' }); wb.showDoc(d.id); ed().setPosition({ lineNumber: 1, column: 1 });
    kb.setLastMacro([{ t: 'cmd', id: 'cursorHome' }, { t: 'type', text: '// ' }, { t: 'cmd', id: 'cursorDown' }]); await run('macro.playToEnd'); await sleep(200);
    return d.model.getValue() === '// a\n// b\n// c\n' || d.model.getValue();
  });
  await check('FR-ED04 column editor sequence (core)', async () => { const T = await import('/core/textTools.mjs'); return T.columnSequence(3, { start: 9, pad: 2 }).join() === '09,10,11'; });
  await check('FR-ED03 block select mode toggles columnSelection', async () => { await run('edit.toggleBlockSelect'); const on = ed().getOption(monaco.editor.EditorOption.columnSelection); await run('edit.toggleBlockSelect'); return on === true && ed().getOption(monaco.editor.EditorOption.columnSelection) === false; });
  await check('FR-V01/V02 split + clone shares one model', async () => { await wb.openAndShow(P('README.md')); await run('view.split'); const same = wb.groups.length === 2 && wb.groups[0].editor.getModel() === wb.groups[1].editor.getModel(); return same || wb.groups.length; });
  await check('FR-V03 sync scroll on/off', async () => { await run('view.syncScroll'); const on = state.syncScroll; await run('view.syncScroll'); return on === true && state.syncScroll === false; });
  await check('FR-X05 markdown preview renders', async () => { wb.focusGroup(0); await wb.openAndShow(P('README.md'), { group: 0 }); await run('view.preview'); await sleep(500); const g = wb.groups[1]; const d = wb.docs.get(g.active); return d?.kind === 'preview' && !!g.customHost.querySelector('iframe')?.srcdoc.includes('<strong>bold</strong>') || d?.kind; });
  await check('join groups', async () => { wb.unsplit(); return wb.groups.length === 1; });

  await check('FR-E01/E02 UTF-16LE BOM round-trip byte-identical', async () => {
    const before = await window.textmason.invoke('fs:readBytes', P('utf16.txt'), 0, 1000);
    const d = await wb.openAndShow(P('utf16.txt')); const enc = d.encoding; const eol = d.eol;
    await a.runCommand('file.save'); const after = await window.textmason.invoke('fs:readBytes', P('utf16.txt'), 0, 1000);
    return enc === 'utf16le' && eol === 'CRLF' && before.length === after.length && before.every((b, i) => b === after[i]) || { enc, eol, b: before.length, a: after.length };
  });
  await check('FR-E01 Windows-1252 decode', async () => { const d = await wb.openAndShow(P('latin.txt')); return d.encoding === 'windows1252' && d.model.getValue().startsWith('café crème') && d.lossless || { enc: d.encoding, text: d.model.getValue() }; });
  await check('FR-E07 unrepresentable char blocks save (main-side check)', async () => { const r = await window.textmason.invoke('fs:write', P('latin-out.txt'), 'naïve ✓', { encoding: 'windows1252' }); return r.ok === false && r.error === 'unrepresentable' && r.chars.includes('✓') || r; });
  await check('FR-F16 binary opens in hex view', async () => { const d = await wb.openAndShow(P('data.bin')); await sleep(300); return d.kind === 'hex' && !!wb.activeGroup().customHost.querySelector('.vline .hexb') || d.kind; });
  await check('FR-B02 large file viewer (40 MB) first page + index', async () => {
    const t0 = Date.now(); const d = await wb.openAndShow(P('big.log')); const firstPage = await until(() => wb.activeGroup().customHost.querySelectorAll('.vline').length > 5 && wb.activeGroup().customHost.querySelector('.vline').textContent.includes('INFO'), 5000); const ms = Date.now() - t0;
    const indexed = await until(() => /[\d,]+ lines$/.test(wb.activeGroup().customHost.querySelector('.ctoolbar .muted')?.textContent || ''), 20000);
    wb.activeGroup().custom.reveal(250000); await sleep(600);
    const hit = [...wb.activeGroup().customHost.querySelectorAll('.vline')].some((n) => n.textContent.includes('ERROR needle'));
    return d.kind === 'large' && !!firstPage && ms < 3000 && !!indexed && hit || { kind: d.kind, firstPage, ms, indexed, hit };
  });
  await check('FR-L03 user defined language detected', async () => { const d = await wb.openAndShow(P('sample.kini')); return d.language === 'textmasonini' || d.language; });
  await check('FR-S03 find in files (indexer, streaming)', async () => {
    let id = null; const early = []; // listen first: the search can finish before invoke() returns its id
    let done = null; const files = new Set(); const off = window.textmason.on('search:event', (m) => { if (id === null) { early.push(m); return; } if (m.id !== id) return; if (m.type === 'batch') m.results.forEach((r) => files.add(r.file.split(/[\\/]/).pop())); if (m.type === 'done') done = m; }); const onEarly = (m) => { if (m.id !== id) return; if (m.type === 'batch') m.results.forEach((r) => files.add(r.file.split(/[\\/]/).pop())); if (m.type === 'done') done = m; };
    id = await window.textmason.invoke('search:start', { query: 'OrderService', isRegex: false, matchCase: true, wholeWord: true, folders: [FX], include: ['*.java'], excludeGlobs: [] }); early.splice(0).forEach(onEarly);
    await until(() => done, 10000); off(); return done && done.count >= 4 && files.has('OrderController.java') && files.has('OrderService.java') || { done, files: [...files] };
  });
  await check('FR-C01/C02 compare with saved', async () => { const d = await wb.openAndShow(P('README.md')); d.model.pushEditOperations([], [{ range: d.model.getFullModelRange(), text: '# Changed\n' }], () => null); await run('compare.withSaved'); await sleep(800); const ok = doc()?.kind === 'diff' && !!wb.activeGroup().customHost.querySelector('.monaco-diff-editor'); await run('file.close'); d.model.undo(); return ok || doc()?.kind; });
  await check('FR-F06 hot exit journal written for dirty doc', async () => { const d = wb.newUntitled({ text: '' }); wb.showDoc(d.id); d.model.setValue('unsaved text 123'); await sleep(1500); const list = await window.textmason.invoke('hotexit:list'); return list.some((j) => j.text === 'unsaved text 123') || list.length; });
  await check('FR-X02 text filter through external command', async () => { const r = await window.textmason.invoke('tool:filter', { command: 'sort', input: 'b\na\nc\n' }); return r.stdout.trim().split(/\r?\n/).join() === 'a,b,c' || r; });
  await check('FR-X03 output parser link', async () => { const { parseOutputLine } = await import('/core/tooling.mjs'); return parseOutputLine('OrderService.java:12: error: cannot find symbol')?.line === 12; });
  await check('FR-K02 keybindings loaded & menu labels', async () => { const { keybindings } = await import('/commands.mjs'); return keybindings.keyFor('file.save') === 'Ctrl+S' && keybindings.map.get('Ctrl+Shift+P') === 'workbench.commandPalette'; });
  await check('FR-F05 session saved with groups', async () => { await a.wb.debouncedSaveSession.flush(); await sleep(300); const s = await window.textmason.invoke('store:get', 'session'); return s.groups?.[0]?.tabs?.length > 3 && s.folder === FX || s; });
  await check('FR-T08 md5 hash command available', () => registry.has('text.md5'));
  await check('statusbar shows encoding + EOL', async () => { await wb.openAndShow(P('utf16.txt')); await sleep(100); const t = document.getElementById('statusbar').innerText; return /UTF-16 LE/.test(t) && /CRLF/.test(t) || t; });
  await check('REG-015 close then immediately reopen the same file keeps a live model', async () => {
    const p = P('README.md'); await wb.openAndShow(p); await run('file.close'); const d = await wb.openAndShow(p); await sleep(1800);
    return !!d && !d.model.isDisposed() && ed().getModel() === d.model || 'disposed';
  });
  results.consoleErrors = errors.filter((e) => !/ResizeObserver/.test(e)).slice(0, 10);
  return results;
})();
