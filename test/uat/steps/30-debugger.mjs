// UAT: Run and Debug with the real debugpy adapter — breakpoint by gutter click, start from launch.json with F5,
// stopped line, Variables view, Debug Console evaluation, step over (F10), continue to the end (F5).
export default async ({ step, R, key, type, click, sleep, until, J, fs, path }) => {
  const file = J('dbg', 'demo.py');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, 'def add(a, b):\n    total = a + b\n    return total\n\nx = 10\ny = add(x, 5)\nprint("result", y)\n');
  const DBG = "const dbg = await import('/features/debug.mjs'); const D = dbg.debugState;";
  const sidebar = () => R('return document.getElementById("sidebar-body").innerText');
  const consoleText = () => R('return document.querySelector(".dbg-console-out").innerText');

  await step('FR-DBG-01 click the glyph margin sets a breakpoint in a .py file (persisted)', async () => {
    await R(`await a.openFolder(${JSON.stringify(path.dirname(path.dirname(file)))}); await wb.openAndShow(${JSON.stringify(file)}); return true`);
    const p = await R(`const ed = wb.activeEditor(); ed.revealLineInCenter(6); await new Promise((r) => setTimeout(r, 150));
      const li = ed.getLayoutInfo(); const rc = ed.getDomNode().getBoundingClientRect(); const lh = ed.getOption(monaco.editor.EditorOption.lineHeight);
      return { x: rc.left + li.glyphMarginLeft + li.glyphMarginWidth / 2, y: rc.top + ed.getTopForLineNumber(6) - ed.getScrollTop() + lh / 2 };`);
    await click(p.x, p.y); await sleep(500);
    const r = await R(`${DBG} return { lines: dbg.breakpointsOf(${JSON.stringify(file)}).map((b) => b.line), glyph: !!document.querySelector('.tm-bp'), stored: (await window.textmason.invoke('store:get', 'debug')).breakpoints }`);
    return (r.lines.join() === '6' && r.glyph && Object.values(r.stored).some((l) => l.some((b) => b.line === 6))) || r;
  });

  await step('FR-DBG-02 F9 toggles a breakpoint at the cursor', async () => {
    await R('wb.activeEditor().setPosition({ lineNumber: 2, column: 1 }); wb.activeEditor().focus(); return true');
    await key('F9'); await sleep(200);
    const on = await R(`${DBG} return dbg.breakpointsOf(${JSON.stringify(file)}).map((b) => b.line).join()`);
    await key('F9'); await sleep(200);
    const off = await R(`${DBG} return dbg.breakpointsOf(${JSON.stringify(file)}).map((b) => b.line).join()`);
    return (on === '2,6' && off === '6') || { on, off };
  });

  await step('FR-DBG-03 create a launch configuration and start it with F5: stopped line shown', async () => {
    await R(`${DBG} await dbg.createLaunchConfiguration({ name: 'Python: demo', type: 'python', request: 'launch', program: '\${file}', cwd: '\${fileDirname}', console: 'integratedTerminal' }); return true`);
    await R('wb.activeEditor().focus(); return true');
    await key('F5');
    const ok = await until(`${DBG} return D.frame?.line === 6 && !!document.querySelector('.tm-debug-line')`, 30000);
    const r = await R(`return { path: wb.activeDoc()?.path, debugging: document.body.classList.contains('debugging'), toolbar: !document.querySelector('.debug-toolbar').hidden, launch: await window.textmason.invoke('fs:stat', ${JSON.stringify(J('.textmason', 'launch.json'))}) }`);
    return (ok && r.path.endsWith('demo.py') && r.debugging && r.toolbar && r.launch.exists) || { ok, r, console: await consoleText() };
  });

  await step('FR-DBG-04 Variables view shows x = 10', async () => {
    await R('await a.revealView("debug"); return true');
    const ok = await until('const t = document.getElementById("sidebar-body").innerText; return /x:\\s*10/.test(t) && /call stack/i.test(t)', 10000);
    return ok || await sidebar();
  });

  await step('FR-DBG-05 evaluate in the Debug Console (typed with the keyboard)', async () => {
    await R('await registry.run("debug.console"); return true'); await sleep(200);
    await type('x * 3'); await key('Enter');
    const ok = await until('return document.querySelector(".dbg-console-out").innerText.includes("30")', 10000);
    return ok || await consoleText();
  });

  await step('FR-DBG-06 hover shows a variable value while stopped', async () => {
    await R('const ed = wb.activeEditor(); ed.focus(); ed.setPosition({ lineNumber: 6, column: 10 }); ed.trigger("uat", "editor.action.showHover", null); return true');
    await sleep(1500);
    const ok = await until('return (document.querySelector(".monaco-hover:not(.hidden)")?.innerText || "").includes("x = 10")', 8000);
    await key('Escape');
    return ok || await R('return [...document.querySelectorAll("[class*=hover]")].map((n) => n.className + ":" + n.innerText.slice(0, 80)).join(" | ") || "no hover"');
  });

  await step('FR-DBG-07 step over with F10 moves to the next line', async () => {
    await R('wb.activeEditor().focus(); return true');
    await key('F10');
    const ok = await until(`${DBG} return D.frame?.line === 7`, 15000);
    return ok || await R(`${DBG} return { line: D.frame?.line, state: [...D.sessions.values()].map((s) => s.info.state) }`);
  });

  await step('FR-DBG-08 continue with F5 runs to the end; program output in the Debug Console', async () => {
    await key('F5');
    const ok = await until(`${DBG} return D.sessions.size === 0 && !document.body.classList.contains('debugging') && document.querySelector('.dbg-console-out').innerText.includes('result 15')`, 20000);
    return ok || { console: await consoleText(), sessions: await R(`${DBG} return D.sessions.size`) };
  });

  await R(`${DBG} await registry.run('debug.removeAllBreakpoints'); return true`);
  // Windows keeps a folder busy until the debugged Python has fully exited
  for (const d of [J('.textmason'), path.dirname(file)]) { try { fs.rmSync(d, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 }); } catch (e) { console.log(`cleanup: ${e.message}`); } }
};
