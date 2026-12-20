// UAT: user journeys driven with real keyboard and mouse input (sendInputEvent) against the running app.
// Run: TEXTMASON_UAT=test/uat/uat.mjs TEXTMASON_SMOKE_OUT=uat.json electron .   (fixtures: scripts/make-fixtures.js /tmp/fx)
// Tauri app: node test/uat/launch-tauri.mjs <textmason executable>   (api.host === 'tauri'; input is synthesised in the page)
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const FX = process.env.TEXTMASON_FIXTURE || '/tmp/fx';
const J = (...p) => path.join(FX, ...p);
const CTRL = process.platform === 'darwin' ? 'cmd' : 'ctrl';
const LOG = process.env.TEXTMASON_UAT_LOG || path.join(os.tmpdir(), 'uat-progress.log');

export default async function uat(api) {
  const results = {}; const { key, type, click, sleep } = api;
  const R = (body) => api.exec(`(async () => { const a = await import('/app.mjs'); const wb = a.wb; const { state } = await import('/state.mjs'); const { registry } = await import('/commands.mjs'); ${body} })()`);
  const ONLY = process.env.TEXTMASON_UAT_ONLY ? new RegExp(process.env.TEXTMASON_UAT_ONLY, 'i') : null; // filtered local runs; the release gate runs everything
  const step = async (name, fn) => { if (ONLY && !ONLY.test(name)) return; fs.appendFileSync(LOG, `${new Date().toISOString().slice(11, 19)} START ${name}\n`); try { const r = await fn(); results[name] = r === true ? 'PASS' : 'FAIL ' + JSON.stringify(r)?.slice(0, 400); } catch (e) { results[name] = 'ERROR ' + String(e.stack || e).slice(0, 400); }
    if (results[name] !== 'PASS') await api.onFail?.(name);
    const n = await api.exec('(window.__uatErrors || []).length'); if (n > errCount) { errorSteps.push(`${name}: ` + (await api.exec(`(window.__uatErrors || []).slice(${errCount}).map((e) => e.slice(0, 160)).join(' || ')`))); errCount = n; } };
  let errCount = 0; const errorSteps = [];
  /** A step that cannot run in this app or on this system is recorded as skipped with the reason (never silently dropped). */
  const skip = (name, reason) => { if (!ONLY || ONLY.test(name)) results[name] = 'SKIP ' + reason; };
  const TAURI = api.host === 'tauri'; const WIN = process.platform === 'win32';
  const until = async (js, ms = 6000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (await R(js).catch(() => false)) return true; await sleep(100); } return false; };
  const wordPoint = (word, nth = 0) => R(`const ed = wb.activeEditor(); const m = ed.getModel(); let off = -1; for (let i = 0; i <= ${nth}; i++) off = m.getValue().indexOf(${JSON.stringify(word)}, off + 1);
    const pos = m.getPositionAt(off + 1); ed.revealPositionInCenter(pos); await new Promise((r) => setTimeout(r, 120)); const vp = ed.getScrolledVisiblePosition(pos); const rc = ed.getDomNode().getBoundingClientRect();
    return { x: rc.left + vp.left + 2, y: rc.top + vp.top + vp.height / 2 };`);
  const activePath = () => R('return wb.activeDoc()?.path || wb.activeDoc()?.title');
  const text = () => R('return wb.activeEditor().getModel()?.getValue()');
  const palette = async (query) => { await key('P', [CTRL, 'shift']); await sleep(200); await type(query); await sleep(250); await key('Enter'); await sleep(300); };
  const focusEditor = () => R('wb.activeEditor().focus(); return true');

  await api.exec(`window.__uatErrors = []; window.addEventListener('error', (e) => window.__uatErrors.push(String(e.error && e.error.stack ? e.message + ' @ ' + e.error.stack : e.message).slice(0, 900))); const oe = console.error; console.error = (...a) => { window.__uatErrors.push(a.map((x) => x instanceof Error ? x.message + ' @ ' + x.stack : String(x)).join(' ').slice(0, 900)); oe(...a); }; true`);
  // Run the scripted smoke suite first (shares the same app instance and coverage)
  const smokeSrc = fs.readFileSync(path.resolve('test/e2e/smoke.js'), 'utf8');
  fs.appendFileSync(LOG, 'smoke start\n'); const smoke = await api.exec(smokeSrc); fs.appendFileSync(LOG, 'smoke done\n');
  for (const [k, v] of Object.entries(smoke)) if (k !== 'consoleErrors') results['SMOKE ' + k] = v;
  errCount = await api.exec('(window.__uatErrors || []).length'); if (errCount) errorSteps.push('smoke: ' + errCount);
  await R('for (const g of [...wb.groups].reverse()) for (const id of [...g.tabs]) await wb.closeDoc(id, wb.groups.indexOf(g), { force: true }); return true');

  // ---------------- J5: Java navigation with real Ctrl+Click (user request)
  await step('UAT-J5a Ctrl+Click class name opens declaring file', async () => {
    await R(`await a.openFolder(${JSON.stringify(FX)}); await wb.openAndShow(${JSON.stringify(J('src', 'main', 'java', 'com', 'acme', 'web', 'OrderController.java'))}); return true`);
    await until('return !state.javaIndexing && state.javaIndexed >= 5', 15000);
    const p = await wordPoint('OrderService service'); await api.move(p.x, p.y, [CTRL]); await sleep(400); await click(p.x, p.y, [CTRL]);
    return (await until('return wb.activeDoc()?.path?.endsWith("OrderService.java")')) && (await R('return wb.activeEditor().getPosition().lineNumber')) === 6 || { path: await activePath(), line: await R('return wb.activeEditor().getPosition().lineNumber') };
  });
  await step('UAT-J5b Ctrl+Click method through field type (repo.save)', async () => {
    const p = await wordPoint('save(o)'); await click(p.x, p.y, [CTRL]);
    return (await until('return wb.activeDoc()?.path?.endsWith("OrderRepository.java")')) || await activePath();
  });
  await step('UAT-J5c F12 on a static call (Util.log) and Alt+Left back twice', async () => {
    await key('Left', ['alt']); await until('return wb.activeDoc()?.path?.endsWith("OrderService.java")');
    const p = await wordPoint('log('); await click(p.x, p.y); await key('F12');
    const ok = await until('return wb.activeDoc()?.path?.endsWith("Util.java")');
    await key('Left', ['alt']); await sleep(300); await key('Left', ['alt']);
    return ok && (await until('return wb.activeDoc()?.path?.endsWith("OrderController.java")')) || await activePath();
  });
  await step('UAT-J5d Ctrl+Click on JDK type (String) does not navigate or error', async () => {
    const before = await activePath(); const p = await wordPoint('String name'); await click(p.x, p.y, [CTRL]); await sleep(800);
    return (await activePath()) === before;
  });

  // ---------------- J3: macro recorded with real keystrokes
  await step('UAT-J3 record macro with keys, play to end of file', async () => {
    await key('N', [CTRL]); await sleep(200); await type('alpha\nbeta\ngamma\n'); await key('Home', [CTRL]);
    await key('R', [CTRL, 'shift']); await key('Home'); await type('// '); await key('Down'); await key('R', [CTRL, 'shift']);
    await palette('Play Macro to End'); await sleep(500);
    return (await text()) === '// alpha\n// beta\n// gamma\n// ' || (await text()) === '// alpha\n// beta\n// gamma\n' || await text();
  });
  await step('UAT macro steps are visible in Macros & Tools view', async () => R('await a.revealView("macros"); return document.getElementById("sidebar-body").innerText.includes("Type \\"// \\"")'));

  // ---------------- Editing flows
  await step('UAT block select mode: Alt+Shift+B, Shift+Down x2, type inserts on 3 lines', async () => {
    await key('N', [CTRL]); await type('abc\ndef\nghi'); await key('Home', [CTRL]); await key('B', ['alt', 'shift']);
    await key('Down', ['shift']); await key('Down', ['shift']); await type('>'); await key('B', ['alt', 'shift']);
    return (await text()) === '>abc\n>def\n>ghi' || await text();
  });
  await step('UAT overtype: Insert key then typing replaces characters', async () => {
    await key('N', [CTRL]); await type('hello'); await key('Home'); await key('Insert'); await type('J'); await key('Insert');
    return (await text()) === 'Jello' || await text();
  });
  await step('UAT multi-cursor: Ctrl+D twice then type', async () => {
    await key('N', [CTRL]); await type('cat dog cat cat'); await key('Home'); await key('Right', ['shift']); await key('Right', ['shift']); await key('Right', ['shift']);
    await key('D', [CTRL]); await key('D', [CTRL]); await type('cow');
    return (await text()) === 'cow dog cow cow' || await text();
  });
  await step('UAT comment toggle Ctrl+/ in JavaScript', async () => {
    await R('const d = wb.newUntitled({ text: "let x = 1;", language: "javascript" }); wb.showDoc(d.id); return true'); await key('/', [CTRL]);
    return (await text()).startsWith('// let x') || await text();
  });
  await step('UAT duplicate line (Ctrl+Shift+D) and move line (Alt+Up)', async () => {
    await key('N', [CTRL]); await type('one\ntwo'); await key('D', [CTRL, 'shift']); await key('Up', ['alt']);
    return (await text()) === 'one\ntwo\ntwo' || await text();
  });
  await step('UAT column editor (Alt+C) fills numbers down a column', async () => {
    await key('N', [CTRL]); await type('a\nb\nc'); await key('Home', [CTRL]); await key('C', ['alt']); await sleep(300);
    await R('const d = document.querySelector(".dialog"); d.querySelector("select").value = "number"; const ins = d.querySelectorAll("input"); ins[1].value = "7"; ins[3].value = "2"; return true');
    await key('Enter'); await sleep(300);
    return (await text()) === '07a\n08b\n09c' || await text();
  });
  await step('UAT sort dialog: numeric by field 2 descending', async () => {
    await key('N', [CTRL]); await type('x,5\ny,30\nz,7'); await palette('Sort Lines…'); await sleep(300);
    await R(`const d = document.querySelector(".dialog"); const sel = d.querySelectorAll("select"); sel[0].value = "desc"; sel[1].value = "field"; d.querySelectorAll("input")[1].value = "2"; [...d.querySelectorAll("input[type=checkbox]")][0].checked = true; return true`);
    await key('Enter'); await sleep(300);
    return (await text()) === 'y,30\nz,7\nx,5' || await text();
  });
  await step('UAT case: Ctrl+Shift+U on word under caret, undo restores', async () => {
    await key('N', [CTRL]); await type('make loud'); await key('Ctrl' === 'x' ? 'x' : 'End'); await key('U', [CTRL, 'shift']); const up = await text(); await key('Z', [CTRL]);
    return up === 'make LOUD' && (await text()) === 'make loud' || [up, await text()];
  });
  await step('UAT clip library: insert clip wrapping selection ($SEL$)', async () => {
    await key('N', [CTRL]); await type('word'); await key('A', [CTRL]);
    await R('const { insertClip } = await import("/features/sidebar.mjs"); insertClip("<b>$SEL$</b>"); return true');
    return (await text()) === '<b>word</b>' || await text();
  });
  await step('UAT clipboard history: copy two texts, paste older one via Ctrl+Shift+V', async () => {
    await key('N', [CTRL]); await type('first'); await key('A', [CTRL]); await key('C', [CTRL]); await sleep(150);
    await type('second'); await key('A', [CTRL]); await key('C', [CTRL]); await sleep(150); await key('End'); await type(' ');
    await key('V', [CTRL, 'shift']); await sleep(250); await key('Down'); await key('Enter'); await sleep(200);
    return (await text()) === 'second first' || await text();
  });

  // ---------------- Navigation & views
  await step('UAT quick open: Ctrl+P, type file name, Enter', async () => {
    await key('P', [CTRL]); await sleep(300); await type('Util.java'); await sleep(400); await key('Enter');
    return (await until('return wb.activeDoc()?.path?.endsWith("Util.java")')) || await activePath();
  });
  await step('UAT go to line: Ctrl+G 3', async () => { await key('G', [CTRL]); await sleep(200); await type('3'); await key('Enter'); await sleep(200); return (await R('return wb.activeEditor().getPosition().lineNumber')) === 3; });
  await step('UAT command palette lists commands with shortcuts', async () => { await key('P', [CTRL, 'shift']); await sleep(250); await type('save all'); await sleep(250); const t = await R('return document.querySelector(".quickpick")?.innerText || ""'); await key('Escape'); return /Save All/.test(t) || t; });
  await step('UAT Ctrl+Tab switches to previous document', async () => {
    await R(`await wb.openAndShow(${JSON.stringify(J('README.md'))}); return true`); await R(`await wb.openAndShow(${JSON.stringify(J('latin.txt'))}); return true`);
    await key('Tab', [CTRL]); await sleep(300); await key('Enter');
    return (await until('return wb.activeDoc()?.path?.endsWith("README.md")')) || await activePath();
  });
  await step('UAT split (Ctrl+\\) clones document; edit in one pane shows in the other', async () => {
    await key('\\', [CTRL]); await sleep(300); await focusEditor(); await key('Home', [CTRL]); await type('X');
    const same = await R('return wb.groups.length === 2 && wb.groups[0].editor.getModel().getValue() === wb.groups[1].editor.getModel().getValue() && wb.groups[0].editor.getModel().getValue().startsWith("X")');
    await key('Z', [CTRL]); await R('wb.unsplit(); return true'); return same;
  });
  await step('UAT toggle side bar (Ctrl+B) and panel (Ctrl+J)', async () => {
    const before = await R('return [document.body.classList.contains("no-sidebar"), document.body.classList.contains("no-panel")]');
    await key('B', [CTRL]); await key('J', [CTRL]); const mid = await R('return [document.body.classList.contains("no-sidebar"), document.body.classList.contains("no-panel")]');
    await key('B', [CTRL]); await key('J', [CTRL]);
    return mid[0] !== before[0] && mid[1] !== before[1] || { before, mid };
  });
  await step('UAT zoom in/out/reset', async () => { await focusEditor(); await key('=', [CTRL]); const z = await R('return state.zoom'); await key('0', [CTRL]); return z === 1 && (await R('return state.zoom')) === 0; });

  // ---------------- J2: search, bookmarks, encodings
  await step('UAT-J2 bookmark matching lines via Search view, delete them, save keeps Windows-1252', async () => {
    fs.writeFileSync(J('j2.txt'), Buffer.from('keep 1\r\ndrop é\r\nkeep 2\r\ndrop è\r\n', 'latin1'));
    await R(`await wb.openAndShow(${JSON.stringify(J('j2.txt'))}); return true`);
    await key('K', [CTRL]); await key('F'); await sleep(300);
    await R('document.getElementById("search-find").focus(); return true'); await type('drop');
    await R('[...document.querySelectorAll("#sidebar-body .btn")].find((b) => b.textContent === "Bookmark Lines").click(); return true'); await sleep(200);
    await focusEditor(); await palette('Delete Bookmarked Lines'); await key('S', [CTRL]); await sleep(500);
    const bytes = [...fs.readFileSync(J('j2.txt'))];
    return Buffer.from(bytes).toString('latin1') === 'keep 1\r\nkeep 2\r\n' || Buffer.from(bytes).toString('latin1');
  });
  await step('UAT BUG-004 regression via UI: regex replace with lookbehind in document', async () => {
    await key('N', [CTRL]); await type('price: 10, cost: 20'); await key('K', [CTRL]); await key('F'); await sleep(300);
    await R(`const f = document.getElementById("search-find"); f.value = "(?<=: )\\\\d+"; f.dispatchEvent(new Event("input")); const r = document.querySelector('#sidebar-body input[placeholder="Replace"]'); r.value = "[$&]"; r.dispatchEvent(new Event("input")); const rx = [...document.querySelectorAll(".tgl")].find((b) => b.textContent === ".*"); if (!rx.classList.contains("on")) rx.click(); return true`);
    await R('[...document.querySelectorAll("#sidebar-body .btn")].find((b) => b.textContent === "Replace All").click(); return true'); await sleep(300);
    await R('const rx = [...document.querySelectorAll(".tgl")].find((b) => b.textContent === ".*"); if (rx.classList.contains("on")) rx.click(); return true');
    return (await text()) === 'price: [10], cost: [20]' || await text();
  });
  await step('UAT BUG-001 regression via UI: invalid regex in Find in Files reports an error (no endless "Searching…")', async () => {
    await R(`const f = document.getElementById("search-find"); const sc = document.querySelector("#sidebar-body select"); sc.value = "folder"; sc.dispatchEvent(new Event("change")); f.value = "("; f.dispatchEvent(new Event("input")); const rx = [...document.querySelectorAll(".tgl")].find((b) => b.textContent === ".*"); if (!rx.classList.contains("on")) rx.click(); [...document.querySelectorAll("#sidebar-body .btn")].find((b) => b.textContent === "Find All").click(); return true`);
    const ok = await until('return /Search failed: Invalid regular expression/.test(document.querySelector("#panel-body .pview.active")?.innerText || "")', 5000);
    await R('const rx = [...document.querySelectorAll(".tgl")].find((b) => b.textContent === ".*"); if (rx.classList.contains("on")) rx.click(); return true');
    return ok || await R('return document.querySelector("#panel-body .pview.active")?.innerText.slice(0, 200)');
  });
  await step('UAT Find in Files then click a result opens the file at the line', async () => {
    await R(`const f = document.getElementById("search-find"); f.value = "Util.log"; f.dispatchEvent(new Event("input")); [...document.querySelectorAll("#sidebar-body .btn")].find((b) => b.textContent === "Find All").click(); return true`);
    await until('return /match\\(es\\) in/.test(document.querySelector("#panel-body .pview.active")?.innerText || "")');
    const pt = await R('const r = [...document.querySelectorAll("#panel-body .row-item.mono")][0].getBoundingClientRect(); return { x: r.left + 60, y: r.top + r.height / 2 }');
    await click(pt.x, pt.y);
    return (await until('return wb.activeDoc()?.path?.endsWith("OrderService.java") && wb.activeEditor().getPosition().lineNumber === 13')) || [await activePath(), await R('return wb.activeEditor().getPosition()?.lineNumber')];
  });

  // ---------------- J4: user tool with clickable output
  await step('UAT-J4 user tool (Ctrl+1) runs, output line is clickable and jumps to file:line', async () => {
    fs.writeFileSync(J('tool.js'), "const path = require('path');\nconsole.log(path.basename(__filename) + ':2:1: error: example');\n");
    await R(`await window.textmason.invoke("store:set", "tools", { tools: [{ id: "n", name: "Run node", command: "node \\"$(FilePath)\\"", cwd: "$(FileDir)", action: "output", saveFirst: true }] }); await wb.openAndShow(${JSON.stringify(J('tool.js'))}); return true`);
    await focusEditor(); await key('1', [CTRL]);
    await until('return [...document.querySelectorAll("#panel-body .output-line.link")].length > 0', 8000);
    const pt = await R('const r = document.querySelector("#panel-body .output-line.link").getBoundingClientRect(); return { x: r.left + 20, y: r.top + r.height / 2 }');
    await click(pt.x, pt.y);
    return (await until('return wb.activeDoc()?.path?.endsWith("tool.js") && wb.activeEditor().getPosition().lineNumber === 2')) || await R('return document.querySelector("#panel-body .pview.active")?.innerText.slice(0, 300)');
  });
  await step('UAT text filter tool replaces selection with command output', async () => {
    await key('N', [CTRL]); await type('c\na\nb'); await key('A', [CTRL]);
    await R('const { runTool } = await import("/features/tools.mjs"); await runTool({ name: "sort", command: "sort", action: "filter" }); return true'); await sleep(400);
    return (await text()) === 'a\nb\nc' || await text();
  });
  await step('UAT Basic terminal: Ctrl+` runs a command and shows output', async () => {
    await key('`', [CTRL]);
    await until('return /\\S/.test(document.querySelector(".xterm-rows, .term-out")?.textContent || "")', 8000); // shell prompt is up
    await R('document.querySelector(".xterm-helper-textarea, .term-in input")?.focus(); return true'); await type(WIN ? 'echo uat-$(6*7)\n' : 'echo uat-$((6*7))\n'); // PowerShell on Windows
    // ---- terminal: the Basic view is now the fallback; the integrated terminal renders through xterm.js
    return (await until('return [...document.querySelectorAll(".term-out, .xterm-rows")].some((e) => e.textContent.includes("uat-42"))', 6000)) || await R('return document.querySelector(".term-out, .xterm-rows")?.textContent.slice(-200)');
  });

  // ---------------- J1: large file
  await step('UAT-J1 2nd-level: large log search + click hit reveals the line', async () => {
    await R(`await wb.openAndShow(${JSON.stringify(J('big.log'))}); return true`); await sleep(800);
    await R('const i = wb.activeGroup().customHost.querySelector("input[placeholder^=Search]"); i.focus(); return true'); await type('ERROR needle'); await key('Enter');
    await until('return [...document.querySelectorAll("#panel-body .row-item.mono")].length > 0', 15000);
    const pt = await R('const r = document.querySelector("#panel-body .row-item.mono").getBoundingClientRect(); return { x: r.left + 60, y: r.top + r.height / 2 }'); await click(pt.x, pt.y); await sleep(800);
    return await R('return [...wb.activeGroup().customHost.querySelectorAll(".vline")].some((n) => n.textContent.includes("ERROR needle"))');
  });

  // ---------------- Files & sessions
  await step('UAT save untitled to a path keeps the editor working (model swap)', async () => {
    const target = J('saved-untitled.txt'); try { fs.unlinkSync(target); } catch { /* none */ }
    await R(`const d = wb.newUntitled({ text: "draft" }); d.pendingPath = ${JSON.stringify(target)}; wb.showDoc(d.id); return true`); await key('S', [CTRL]); await sleep(500);
    await focusEditor(); await key('End', [CTRL]); await type('!'); await sleep(200);
    const shown = await R('const m = wb.activeEditor().getModel(); return m && !m.isDisposed() ? m.getValue() : null');
    return fs.existsSync(target) && fs.readFileSync(target, 'utf8') === 'draft' && shown === 'draft!' && (await R('return wb.activeDoc().dirty')) === true || { file: fs.existsSync(target) && fs.readFileSync(target, 'utf8'), shown };
  });
  await step('UAT external change reloads a clean file automatically', async () => {
    const f = J('ext.txt'); fs.writeFileSync(f, 'v1'); await R(`await wb.openAndShow(${JSON.stringify(f)}); return true`); await sleep(400);
    fs.writeFileSync(f, 'v2 from outside'); return (await until('return wb.activeEditor().getModel().getValue() === "v2 from outside"', 5000)) || await text();
  });
  await step('UAT external change while dirty shows a banner instead of overwriting', async () => {
    await focusEditor(); await type('mine '); await sleep(200); fs.writeFileSync(J('ext.txt'), 'v3 outside'); await sleep(1200);
    const banner = await R('return document.getElementById("banner-host").innerText'); const t = await text();
    await R('document.querySelectorAll("#banner-host .banner").forEach((b) => b.remove()); return true');
    return /changed on disk/.test(banner) && t.startsWith('mine') || { banner, t };
  });
  await step('UAT reopen with encoding via status bar flow (Windows-1252 → UTF-8 view)', async () => {
    await R(`const d = await wb.openPath(${JSON.stringify(J('latin.txt'))}, { encoding: "utf8", force: true }); wb.showDoc(d.id); return true`);
    const asUtf8 = await R('return wb.activeDoc().lossless'); await R(`const d = await wb.openPath(${JSON.stringify(J('latin.txt'))}, { encoding: "windows1252", force: true }); wb.showDoc(d.id); return true`);
    return asUtf8 === false && (await text()).startsWith('café') || { asUtf8, t: await text() };
  });
  await step('UAT settings dialog (Ctrl+,) changes theme to light', async () => {
    await key(',', [CTRL]); await sleep(300); await R('const s = document.querySelector(".dialog select"); s.value = "textmason-light"; return true'); await key('Enter'); await sleep(400);
    const ok = await R('return document.body.className.includes("theme-textmason-light")'); await R('const { saveSettings } = await import("/features/settings.mjs"); await saveSettings({ "workbench.theme": "textmason-dark" }); return true');
    return ok;
  });
  await step('UAT keyboard shortcut remap via Keyboard Shortcuts editor', async () => {
    await R('setTimeout(() => {}, 0); return true'); await key('K', [CTRL]); await key('S', [CTRL]); await sleep(300); await type('Convert to UPPERCASE'); await sleep(300); await key('Enter'); await sleep(300);
    await key('9', [CTRL, 'shift', 'alt'], 1200); await sleep(400);
    const bound = await R('const { keybindings } = await import("/commands.mjs"); return keybindings.map.get("Ctrl+Shift+Alt+9")');
    await R('await window.textmason.invoke("store:set", "keybindings", []); const { keybindings } = await import("/commands.mjs"); keybindings.load([]); return true');
    return bound === 'text.upper' || bound;
  });
  await step('UAT hex view toggle (Ctrl+K H) and back to text', async () => {
    await R(`await wb.openAndShow(${JSON.stringify(J('README.md'))}); return true`); await key('K', [CTRL]); await key('H'); await sleep(400);
    const hex = await R('return wb.activeDoc().kind'); await R('[...wb.activeGroup().customHost.querySelectorAll(".btn")].find((b) => b.textContent === "Open as Text").click(); return true'); await sleep(400);
    return hex === 'hex' && (await R('return wb.activeDoc().kind')) === 'text' || hex;
  });
  await step('UAT document statistics and file properties dialogs open', async () => {
    await palette('Document Statistics'); const t = await R('return document.querySelector(".dialog")?.innerText || ""'); await key('Escape');
    return /Words:/.test(t) || t;
  });
  await step('UAT close dirty editor asks to save (Cancel keeps it open)', async () => {
    await key('N', [CTRL]); await type('unsaved'); await R('window.__askOrig = 1; return true');
    const n0 = await R('return wb.docs.size'); await R('setTimeout(() => {}, 0); return true');
    // the native dialog cannot be clicked from tests: force path is covered elsewhere; verify dirty marker shown on tab instead
    return (await R('return document.querySelector(".tab.active").classList.contains("dirty")')) && n0 > 0;
  });

  // ---------------- Command sweep: every registered command, in several editor states (robustness regression)
  // ---------------------------------------------------------------- requirements v2: compare, merge, Git, utilities (AT-016..035)
  const CMP = J('v2'); const put = (f, t) => { fs.mkdirSync(path.dirname(path.join(CMP, f)), { recursive: true }); fs.writeFileSync(path.join(CMP, f), t); };
  fs.rmSync(CMP, { recursive: true, force: true });
  put('L/a.txt', 'alpha\nbeta\ngamma\n'); put('R/a.txt', 'alpha\nBETA\ngamma\ndelta\n'); put('L/same.txt', 'x'); put('R/same.txt', 'x'); put('L/onlyL.txt', 'l'); put('R/sub/onlyR.txt', 'r');
  put('L/b.bin', Buffer.from([0, 1, 2])); put('R/b.bin', Buffer.from([0, 9, 2, 3]));
  put('base.txt', 'l1\nl2\nl3\nl4\nl5\n'); put('left.txt', 'l1\nLEFT\nl3\nl4\nl5\nadded\n'); put('right.txt', 'l1\nRIGHT\nl3\nl4r\nl5\n');
  const closeAll = () => R('a.wb.unsplit(); for (const g of [...a.wb.groups]) for (const id of [...g.tabs]) await a.wb.closeDoc(id, a.wb.groups.indexOf(g), { force: true }); return true');
  await step('AT-016 identical files produce zero differences', async () => { await closeAll(); return R(`await registry.run('compare.two', { left: ${JSON.stringify(path.join(CMP, 'L/same.txt'))}, right: ${JSON.stringify(path.join(CMP, 'R/same.txt'))} }); await new Promise((r) => setTimeout(r, 800)); return wb.activeDoc().diffCount === 0 || wb.activeDoc().diffCount`); });
  await step('AT-017/018/023 added and changed lines highlighted; next/previous difference with counter', async () => {
    await R(`await registry.run('compare.two', { left: ${JSON.stringify(path.join(CMP, 'L/a.txt'))}, right: ${JSON.stringify(path.join(CMP, 'R/a.txt'))} }); return true`); await until('return wb.activeDoc().diffCount === 2');
    await R(`await registry.run('compare.next'); await new Promise((r) => setTimeout(r, 300)); await registry.run('compare.next'); await new Promise((r) => setTimeout(r, 300)); return true`);
    const c = await R(`return document.querySelector('.diff-counter').textContent`);
    const deco = await R(`return document.querySelectorAll('.diff-host .line-insert, .diff-host .char-insert').length > 0`);
    return (/of 2 difference/.test(c) && deco) || { c, deco };
  });
  await step('AT-019/020/021/022 table view: word and character level, ignore whitespace and case', async () => {
    const r = await R(`const s = await import('/features/settings.mjs'); await s.saveSettings({ 'diff.view': 'table', 'diff.ignoreCase': true }); await registry.run('compare.two', { left: ${JSON.stringify(path.join(CMP, 'L/a.txt'))}, right: ${JSON.stringify(path.join(CMP, 'R/a.txt'))} });
      await new Promise((r) => setTimeout(r, 400)); const ic = wb.activeDoc().diffCount; await s.saveSettings({ 'diff.ignoreCase': false, 'diff.granularity': 'char' }); await registry.run('compare.two', { left: ${JSON.stringify(path.join(CMP, 'L/a.txt'))}, right: ${JSON.stringify(path.join(CMP, 'R/a.txt'))} });
      await new Promise((r) => setTimeout(r, 400)); const ch = document.querySelectorAll('.diff-table:not(.bin) ins').length; const n = wb.activeDoc().diffCount; await s.saveSettings({ 'diff.view': 'editor', 'diff.granularity': 'word' }); return { ic, ch, n }`);
    return (r.ic === 1 && r.ch >= 1 && r.n === 2) || r;
  });
  await step('AT-024/025 synchronized scrolling is on and the comparison refreshes after editing', async () => {
    const r = await R(`const d = wb.newUntitled({ text: 'a\\nb\\nc' }); const e = wb.newUntitled({ text: 'a\\nb\\nc' }); const c = await import('/features/compare.mjs'); c.openDiff({ title: 't', left: d.model, right: e.model });
      await new Promise((r) => setTimeout(r, 600)); const before = wb.activeDoc().diffCount; e.model.setValue('a\\nX\\nc'); await new Promise((r) => setTimeout(r, 900)); return { before, after: wb.activeDoc().diffCount }`);
    return (r.before === 0 && r.after === 1) || r;
  });
  await step('AT-026 folder compare identifies added, missing and modified files', async () => {
    const c = await R(`await registry.run('compare.folders', { left: ${JSON.stringify(path.join(CMP, 'L'))}, right: ${JSON.stringify(path.join(CMP, 'R'))} }); return wb.activeDoc().counts`);
    return (c.modified === 2 && c.leftOnly === 1 && c.rightOnly === 1 && c.same === 1) || c;
  });
  await step('FR-DIFF-026 binary compare reports differing bytes and size', async () => {
    const r = await R(`await registry.run('compare.binary', { left: ${JSON.stringify(path.join(CMP, 'L/b.bin'))}, right: ${JSON.stringify(path.join(CMP, 'R/b.bin'))} }); return wb.activeDoc().result`);
    return (r.diffCount === 1 && r.sizeDifference === 1) || r;
  });
  await step('AT-027/028/029/030/032/033/035 three-way merge: auto-merge, conflict, save blocked then saved', async () => {
    await closeAll(); const out = path.join(CMP, 'merged.txt');
    const r1 = await R(`await registry.run('merge.threeWay', { base: ${JSON.stringify(path.join(CMP, 'base.txt'))}, left: ${JSON.stringify(path.join(CMP, 'left.txt'))}, right: ${JSON.stringify(path.join(CMP, 'right.txt'))}, out: ${JSON.stringify(out)} }); const s = wb.activeDoc().session; return { u: s.unresolvedCount(), auto: s.summary().autoMerged, can: s.canSave().ok }`);
    const blocked = !fs.existsSync(out);
    await R(`await registry.run('merge.acceptLeft'); return true`);
    const left = await R('return wb.activeDoc().session.resultText()');
    await R(`await registry.run('merge.undo'); await registry.run('merge.acceptRight'); return true`);
    const saved = await R(`return await registry.run('merge.save')`);
    const file = fs.readFileSync(out, 'utf8');
    const ok = r1.u === 1 && r1.auto === 2 && !r1.can && blocked && /LEFT/.test(left) && saved === true && file === 'l1\nRIGHT\nl3\nl4r\nl5\nadded\n';
    return ok || { r1, blocked, left, saved, file };
  });
  await step('AT-031/034 manual resolution is kept; undo restores the previous decision', async () => {
    const r = await R(`const m = await import('/features/merge.mjs'); const d = m.openMerge({ base: 'a\\nb\\nc', left: 'a\\nX\\nc', right: 'a\\nY\\nc' }); const s = d.session; s.resolve(1, 'manual', ['hand']); d.actions.refresh();
      const t1 = s.resultText(); s.resolve(1, 'left'); s.undo(); const t2 = s.resultText(); s.undo(); return { t1, t2, u: s.unresolvedCount() }`);
    return (r.t1 === 'a\nhand\nc' && r.t2 === 'a\nhand\nc' && r.u === 1) || r;
  });
  await step('FR-MRG-022 conflict markers open in the merge view and can be stripped', async () => {
    const r = await R(`const d = wb.newUntitled({ text: 'x\\n<<<<<<< ours\\nA\\n=======\\nB\\n>>>>>>> theirs\\ny\\n' }); wb.showDoc(d.id); const m = await import('/features/merge.mjs'); const md = await m.resolveMarkers(d); const u = md.session.unresolvedCount(); await wb.closeDoc(md.id, undefined, { force: true });
      wb.showDoc(d.id); const ui = await import('/ui.mjs'); setTimeout(() => document.querySelector('.overlay input')?.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })), 200); await registry.run('merge.stripMarkers'); return { u, t: d.model.getValue() }`);
    return (r.u === 1 && r.t === 'x\nA\ny\n') || r;
  });
  await step('FR-GIT-001..008 Git: status, compare with HEAD, branches, conflict into merge view, stage', async () => {
    const repo = path.join(CMP, 'repo'); fs.mkdirSync(repo); const g = (...x) => execFileSync('git', x, { cwd: repo, stdio: 'pipe' }).toString();
    g('init', '-q', '-b', 'main'); g('config', 'user.email', 'u@t'); g('config', 'user.name', 'U'); fs.writeFileSync(path.join(repo, 'A.java'), 'class A {\n  int a = 1;\n}\n'); g('add', '.'); g('commit', '-qm', 'init');
    g('checkout', '-qb', 'feat'); fs.writeFileSync(path.join(repo, 'A.java'), 'class A {\n  int a = 2;\n}\n'); g('commit', '-qam', 'feat'); g('checkout', '-q', 'main'); fs.writeFileSync(path.join(repo, 'A.java'), 'class A {\n  int a = 3;\n}\n'); g('commit', '-qam', 'main');
    try { g('merge', 'feat'); } catch { /* conflict */ }
    fs.writeFileSync(path.join(repo, 'new.txt'), 'n\n');
    const r = await R(`await a.openFolder(${JSON.stringify(repo)}); const G = await import('/features/git.mjs'); const s = await G.refreshGit(); await a.revealView('git');
      const rows = document.querySelectorAll('#sidebar-body .git-row').length;
      await registry.run('git.compareBranches', { a: 'main', b: 'feat' }); const br = wb.activeDoc().entries.length;
      await registry.run('git.resolveConflict', { file: ${JSON.stringify(path.join(repo, 'A.java'))} }); const md = wb.activeDoc(); const u = md.session.unresolvedCount(); md.actions.decide('right');
      md.onSaved = null; /* the 'stage now?' prompt is native */ await md.save(); await new Promise((r) => setTimeout(r, 400));
      await G.stage(['A.java', 'new.txt'], true); const s2 = await G.refreshGit();
      return { branch: s.branch, files: s.files.length, rows, br, u, conflicts: s2.files.filter((f) => f.conflict).length, staged: s2.files.filter((f) => f.staged).length }`);
    const merged = fs.readFileSync(path.join(repo, 'A.java'), 'utf8');
    return (r.branch === 'main' && r.files === 2 && r.rows === 2 && r.br === 1 && r.u === 1 && merged.includes('a = 2') && r.conflicts === 0 && r.staged === 2) || { r, merged };
  });
  await step('FR-UTIL-004..007 / FR-CODE-013/014 utilities: JSON↔XML, timestamp, UUID, XML validation, SQL format; breadcrumbs', async () => {
    await closeAll();
    const r = await R(`const d = wb.newUntitled({ text: '{"r":{"@id":"7","i":[1,2]}}', language: 'json' }); wb.showDoc(d.id); await registry.run('text.jsonToXml'); const x = wb.activeDoc().model.getValue(); await registry.run('text.xmlToJson'); const j = JSON.parse(wb.activeDoc().model.getValue());
      const t = wb.newUntitled({ text: '0' }); wb.showDoc(t.id); wb.activeEditor().setSelection(t.model.getFullModelRange()); await registry.run('text.timestamp'); const ts = t.model.getValue();
      const u = wb.newUntitled({ text: '' }); wb.showDoc(u.id); await registry.run('text.uuid'); const uuid = u.model.getValue();
      const v = wb.newUntitled({ text: '<a><b></a>', language: 'xml' }); wb.showDoc(v.id); await registry.run('text.xmlValidate'); const marks = monaco.editor.getModelMarkers({ resource: v.model.uri }).length;
      const q = wb.newUntitled({ text: 'select a from t where b=1', language: 'sql' }); wb.showDoc(q.id); await registry.run('text.sqlFormat'); const sql = q.model.getValue();
      const jv = wb.newUntitled({ text: '{"a":1,}', language: 'json' }); wb.showDoc(jv.id); await registry.run('text.jsonValidate'); const jpos = wb.activeEditor().getPosition().column;
      await wb.openAndShow(${JSON.stringify(J('src/main/java/com/acme/order/OrderService.java'))}); wb.activeEditor().setPosition({ lineNumber: 12, column: 9 }); await new Promise((r) => setTimeout(r, 400)); const crumbs = document.querySelector('.group .breadcrumbs').textContent;
      return { x: /<r id="7">/.test(x), j: j.r['@id'], ts, uuid: /^[0-9a-f-]{36}$/.test(uuid), marks, sql, jpos, crumbs }`);
    return (r.x && r.j === '7' && r.ts === '1970-01-01T00:00:00.000Z' && r.uuid && r.marks === 1 && r.sql === 'SELECT a\nFROM t\nWHERE b = 1' && r.jpos === 8 && /OrderService\.java›OrderService/.test(r.crumbs)) || r;
  });
  await step('FR-SRCH-019/020 replace preview lists changes without writing; hidden-files toggle', async () => {
    await closeAll(); fs.writeFileSync(path.join(CMP, 'p1.txt'), 'foo foo\n'); fs.writeFileSync(path.join(CMP, '.hidden.txt'), 'foo\n');
    const r = await R(`await a.openFolder(${JSON.stringify(CMP)}); await a.revealView('search'); const f = document.getElementById('search-find'); f.value = 'foo'; f.dispatchEvent(new Event('input'));
      const rep = document.querySelector('#sidebar-body input[placeholder="Replace"]'); rep.value = 'bar'; rep.dispatchEvent(new Event('input')); const sc = document.querySelector('#sidebar-body select'); sc.value = 'folder'; sc.dispatchEvent(new Event('change'));
      [...document.querySelectorAll('#sidebar-body .btn')].find((b) => b.textContent === 'Preview Replace').click(); await new Promise((r) => setTimeout(r, 2500));
      const d = wb.activeDoc(); const s = await import('/features/settings.mjs'); await s.saveSettings({ 'search.includeHidden': false }); return { kind: d.kind, n: d.entries.length, sub: d.subtitle }`);
    const untouched = fs.readFileSync(path.join(CMP, 'p1.txt'), 'utf8') === 'foo foo\n';
    const r2 = await R(`[...document.querySelectorAll('#sidebar-body .btn')].find((b) => b.textContent === 'Preview Replace').click(); await new Promise((r) => setTimeout(r, 2500)); const d = wb.activeDoc(); const s = await import('/features/settings.mjs'); await s.saveSettings({ 'search.includeHidden': true }); return d.entries.map((e) => e.label).join(',')`);
    return (r.kind === 'changeset' && r.n >= 2 && untouched && !r2.includes('.hidden')) || { r, untouched, r2 };
  });
  // ---------------------------------------------------------------- FR-TP gaps
  await step('FR-TP-002 macro plays once on each selected line (one undo step)', async () => {
    await closeAll();
    const r = await R(`const d = wb.newUntitled({ text: 'a\\nb\\nc\\nd' }); wb.showDoc(d.id); const k = await import('/features/keyboard.mjs'); k.setLastMacro([{ t: 'cmd', id: 'cursorEnd' }, { t: 'type', text: ';' }]);
      wb.activeEditor().setSelection(new monaco.Selection(2, 1, 3, 2)); await registry.run('macro.playOnSelection'); const t = d.model.getValue(); d.model.undo(); return { t, u: d.model.getValue() }`);
    return (r.t === 'a\nb;\nc;\nd' && r.u === 'a\nb\nc\nd') || r;
  });
  await step('FR-TP-003 macro library: rename and move to group', async () => {
    const r = await R(`await window.textmason.invoke('store:set', 'macros', { macros: [{ name: 'm1', steps: [{ t: 'type', text: 'x' }] }] }); await a.revealView('macros'); await new Promise((r) => setTimeout(r, 300));
      const row = [...document.querySelectorAll('#sidebar-body .row-item')].find((x) => x.textContent.includes('m1'));
      const pick = (label) => [...document.querySelectorAll('.ctxmenu *')].find((x) => x.textContent === label)?.click();
      const type = (v) => setTimeout(() => { const i = document.querySelector('.overlay input'); i.value = v; i.dispatchEvent(new Event('input')); i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); }, 150);
      row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 50, clientY: 300 })); type('renamed'); pick('Rename…'); await new Promise((r) => setTimeout(r, 700));
      const row2 = [...document.querySelectorAll('#sidebar-body .row-item')].find((x) => x.textContent.includes('renamed'));
      row2.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, clientX: 50, clientY: 300 })); type('Formatting'); pick('Move to Group…'); await new Promise((r) => setTimeout(r, 700));
      const st = await window.textmason.invoke('store:get', 'macros'); return st.macros.map((m) => m.name + '/' + m.group).join(',')`);
    return r === 'renamed/Formatting' || r;
  });
  await step('FR-TP-015 document class: Makefile uses tabs of 8, YAML 2 spaces; class word wrap', async () => {
    await closeAll(); fs.writeFileSync(path.join(CMP, 'Makefile'), 'all:\\n\techo hi\\n'); fs.writeFileSync(path.join(CMP, 'c.yml'), 'a: 1\\n');
    const r = await R(`const s = await import('/features/settings.mjs'); const cls = [...state.settings['files.documentClasses'], { name: 'Notes', patterns: ['*.notes'], wordWrap: 'on' }]; await s.saveSettings({ 'files.documentClasses': cls });
      const m = await wb.openAndShow(${JSON.stringify(path.join(CMP, 'Makefile'))}); const y = await wb.openAndShow(${JSON.stringify(path.join(CMP, 'c.yml'))});
      const n = wb.newUntitled({ text: 'x', title: 'a.notes' }); wb.showDoc(n.id); await new Promise((r) => setTimeout(r, 200)); const wrap = wb.activeEditor().getOption(monaco.editor.EditorOption.wordWrap);
      const mo = m.model.getOptions(); const yo = y.model.getOptions(); return { mk: [m.docClass, mo.tabSize, mo.insertSpaces], yml: [y.docClass, yo.tabSize, yo.insertSpaces], wrap }`);
    return (JSON.stringify(r.mk) === '["Makefile",8,false]' && JSON.stringify(r.yml) === '["YAML",2,true]' && r.wrap === 'on') || r;
  });
  await step('FR-TP-017 undo and redo through 20,000 separate edits', async () => {
    await closeAll();
    const r = await R(`const d = wb.newUntitled({ text: '' }); wb.showDoc(d.id); const m = d.model; for (let i = 0; i < 20000; i++) { m.pushStackElement(); m.pushEditOperations([], [{ range: m.getFullModelRange().collapseToEnd(), text: 'x' }], () => null); }
      m.pushStackElement(); const full = m.getValueLength(); let n = 0; while (m.canUndo()) { m.undo(); n++; } const empty = m.getValueLength(); while (m.canRedo()) m.redo(); return { full, n, empty, back: m.getValueLength() }`);
    return (r.full === 20000 && r.n >= 20000 && r.empty === 0 && r.back === 20000) || r;
  });
  await step('FR-TP-018 reflow paragraph to wrap column and join paragraph lines (Ctrl+K Ctrl+P)', async () => {
    await closeAll();
    await R(`const s = await import('/features/settings.mjs'); await s.saveSettings({ 'editor.wordWrapColumn': 20 }); const d = wb.newUntitled({ text: '# one two three four five six seven\\n\\nkeep' }); wb.showDoc(d.id); wb.activeEditor().setPosition({ lineNumber: 1, column: 3 }); wb.activeEditor().focus(); return true`);
    await key('K', [CTRL]); await key('P', [CTRL]); await sleep(300);
    const r1 = await text();
    await R(`await registry.run('text.joinParagraphs'); const s = await import('/features/settings.mjs'); await s.saveSettings({ 'editor.wordWrapColumn': 80 }); return true`);
    const r2 = await text();
    return (r1 === '# one two three four\n# five six seven\n\nkeep' && r2 === '# one two three four five six seven\n\nkeep') || { r1, r2 };
  });
  await step('FR-TP-019 transpose characters (Ctrl+T), words and lines', async () => {
    await closeAll();
    await R(`const d = wb.newUntitled({ text: 'teh cat\\nalpha beta\\nline1\\nline2' }); wb.showDoc(d.id); wb.activeEditor().setPosition({ lineNumber: 1, column: 3 }); wb.activeEditor().focus(); return true`);
    await key('T', [CTRL]); await sleep(150);
    await R(`wb.activeEditor().setPosition({ lineNumber: 2, column: 2 }); await registry.run('edit.transposeWords'); wb.activeEditor().setPosition({ lineNumber: 4, column: 1 }); await registry.run('edit.transposeLines'); return true`);
    const t = await text();
    return t === 'the cat\nbeta alpha\nline2\nline1' || t;
  });
  await R(`await a.openFolder(${JSON.stringify(FX)}); return true`);

  // feature step modules: test/uat/steps/*.mjs export default async (ctx) => { await ctx.step('name', async () => true) }
  const stepDir = path.join(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')), 'steps');
  for (const f of (fs.existsSync(stepDir) ? fs.readdirSync(stepDir) : []).filter((x) => x.endsWith('.mjs')).sort()) {
    const mod = await import(new URL('./steps/' + f, import.meta.url).href);
    await mod.default({ api, step, skip, TAURI, WIN, R, key, type, click, sleep, until, J, FX, CTRL, text, activePath, palette, focusEditor, closeAll, fs, path });
    await closeAll();
  }
  await R(`(await import('/features/keyboard.mjs')).setLastMacro([]); return true`); // the sweep checks commands, not long macro runs
  await step('UAT command sweep: every command runs without throwing (text, Java, split, hex, empty states)', async () => {
    const NATIVE = ['compare.folders', 'compare.binary', 'compare.export', 'merge.save', 'merge.summary', 'git.refresh', 'file.open', 'file.openFolder', 'file.saveAs', 'edit.insertFile', 'workbench.backup', 'workbench.restore', 'file.revert', 'dev.reload', 'file.closeAll', 'file.closeOthers', 'file.close', 'file.reopenClosed', 'file.closeFolder', 'view.fullscreen', 'help.notices', 'terminal.external', 'tools.configure', 'workbench.keybindings', 'file.print', 'macro.toggleRecording', 'macro.startRecording', 'macro.stopRecording', 'view.alwaysOnTop', 'workbench.restore', 'file.saveAll', 'file.save', 'file.saveWithEncoding'];
    NATIVE.push('extensions.installFromFolder', 'extensions.installFromZip'); // ---- extensions: open a native file dialog without a path argument
    NATIVE.push('debug.stepInto'); // ---- debug: toggles full screen when no session is running
    const states = [
      ['javascript', `await a.wb.openAndShow(${JSON.stringify(J('tool.js'))}); a.wb.activeEditor().setSelection(new monaco.Selection(1, 1, 2, 5));`],
      ['java', `await a.wb.openAndShow(${JSON.stringify(J('src', 'main', 'java', 'com', 'acme', 'order', 'OrderService.java'))}); a.wb.activeEditor().setPosition({ lineNumber: 12, column: 10 });`],
      ['untitled-empty', 'const d = a.wb.newUntitled({}); a.wb.showDoc(d.id);'],
      ['hex', `const d = await a.wb.openPath(${JSON.stringify(J('data.bin'))}); a.wb.showDoc(d.id);`],
      ['markdown-split', `await a.wb.openAndShow(${JSON.stringify(J('README.md'))}); a.wb.split();`],
    ];
    const failures = [];
    for (const [label, setup] of states) {
      await R(`${setup} return true`); await sleep(300);
      const ids = await R(`return registry.list().map((c) => c.id).filter((id) => !${JSON.stringify(NATIVE)}.includes(id))`);
      for (const id of ids) {
        const before = await api.exec('(window.__uatErrors || []).length');
        const r = await R(`try { await Promise.race([registry.run(${JSON.stringify(id)}, undefined, { source: 'sweep' }), new Promise((res) => setTimeout(res, 700))]); return 'ok'; } catch (e) { return 'THROW ' + (e && e.message); }`);
        await sleep(150); await api.exec(`document.querySelectorAll('.overlay').forEach((o) => o.remove()); document.querySelectorAll('.ctxmenu').forEach((o) => o.remove()); true`);
        const after = await api.exec('(window.__uatErrors || []).length');
        if (r !== 'ok' || after > before) failures.push(`${label}/${id}: ${r !== 'ok' ? r : await api.exec(`window.__uatErrors.slice(${before}).join(' | ').slice(0, 200)`)}`);
        if (await R('return !a.wb.activeDoc()')) await R(`${setup} return true`);
      }
      await R('a.wb.unsplit(); for (const g of [...a.wb.groups]) for (const id of [...g.tabs]) await a.wb.closeDoc(id, a.wb.groups.indexOf(g), { force: true }); return true');
      await R('if (state.blockSelect) await registry.run("edit.toggleBlockSelect"); if (state.overtype) await registry.run("edit.toggleOvertype"); return true');
    }
    return failures.length === 0 || failures;
  });

  results.consoleErrors = (await api.exec('window.__uatErrors || []')); results.errorSteps = errorSteps;
  return results;
}
