// UAT: integrated terminal (xterm.js on node-pty): real keystrokes, interactive programs, resize, links, kill.
// The default shell is bash/zsh on Linux and macOS and PowerShell on Windows, so the typed commands come in both dialects.
export default async ({ api, step, R, key, type, click, sleep, until, FX, CTRL, WIN, path }) => {
  const CLIP = process.platform === 'darwin' ? ['cmd'] : ['ctrl', 'shift']; // terminal copy/paste: Cmd+C/V on macOS
  const sh = WIN
    ? { calc: 'echo uat-$(6*7)', read: '$x = Read-Host; echo "got:$x"', sleep: 'Start-Sleep 30', paste: 'echo pasted-$(2+3)', size: '"$($Host.UI.RawUI.WindowSize.Height) $($Host.UI.RawUI.WindowSize.Width)"', background: 'Start-Job { Start-Sleep 300 } | Out-Null; echo bg-started' }
    : { calc: 'echo uat-$((6*7))', read: 'read x; echo got:$x', sleep: 'sleep 30', paste: 'echo pasted-$((2+3))', size: 'stty size', background: 'sleep 300 & echo bg-started' };
  const rows = 'return [...document.querySelectorAll(".xterm-view.active .xterm-rows > div")].map((d) => d.textContent.replace(/\\u00a0/g, " ").trimEnd()).join("\\n")';
  const screen = () => R(rows);
  const seen = (s, ms = 8000) => until(`${rows.replace('return ', 'return (')}).includes(${JSON.stringify(s)})`, ms);
  // Viewport point of character `offset` in the last row whose text includes `needle` (exact: the whole row equals it).
  const charPoint = (needle, offset, exact = false) => R(`const rows = [...document.querySelectorAll(".xterm-view.active .xterm-rows > div")].filter((d) => ${exact} ? d.textContent.trim() === ${JSON.stringify(needle)} : d.textContent.includes(${JSON.stringify(needle)}));
    const row = rows.pop(); let at = row.textContent.indexOf(${JSON.stringify(needle)}) + ${offset}; const walker = document.createTreeWalker(row, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) { if (at < n.length) { const rg = document.createRange(); rg.setStart(n, at); rg.setEnd(n, at + 1); const r = rg.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; } at -= n.length; }`);
  const focusTerm = () => R('document.querySelector(".xterm-view.active textarea").focus(); return true');

  await step('Terminal: Ctrl+` opens xterm on a real PTY and a typed command renders its output', async () => {
    await R('const d = wb.newUntitled({ text: "keep me" }); wb.showDoc(d.id); wb.activeEditor().focus(); return true');
    await key('`', [CTRL]);
    const up = await until('return !!document.querySelector(".xterm-view.active .xterm-rows") && document.activeElement?.closest(".xterm")', 10000);
    const info = await R('return window.textmason.invoke("pty:info")');
    await sleep(800);
    if (!WIN) await type("PS1='$ '\n"); // CI machines can have names long enough to wrap the prompt and split the text looked for
    await type(sh.calc + '\n');
    return (up && info.available && await seen('uat-42')) || { up, info, screen: await screen() };
  });

  await step('Terminal: interactive read, Ctrl+C interrupt, and editor keys (Ctrl+W) stay in the shell', async () => {
    await focusTerm(); await type(sh.read + '\n'); await sleep(400); await type('hello\n');
    const read = await seen('got:hello');
    await type(sh.sleep + '\n'); await sleep(400); await key('C', ['ctrl']); await sleep(300); await type('echo after-int\n');
    const intr = await seen('after-int', 4000);
    let word;
    if (WIN) { await type('abc def'); await key('W', ['ctrl']); await sleep(300); await key('Escape'); word = true; } // PowerShell's Windows key mode has no Ctrl+W: only check the editor kept its tab
    else { await type('abc def'); await key('W', ['ctrl']); await type('z\n'); word = await seen('abc z'); } // bash/zsh: Ctrl+W deletes "def"
    const doc = await R('return wb.activeDoc()?.model?.getValue()');
    return (read && intr && word && doc === 'keep me') || { read, intr, word, doc, screen: (await screen()).slice(-400) };
  });

  await step('Terminal: Ctrl+Shift+V pastes the clipboard, Ctrl+Shift+C copies the selection', async () => {
    await R(`await window.textmason.invoke("clipboard:write", ${JSON.stringify(sh.paste)}); return true`);
    await focusTerm(); await key('V', CLIP); await sleep(200); await key('Enter');
    const pasted = await seen('pasted-5');
    await type('clear; echo copy-me-77\n'); await seen('\ncopy-me-77');
    await R('await window.textmason.invoke("clipboard:write", "-"); return true');
    const pt = await charPoint('copy-me-77', 2, true); await click(pt.x, pt.y, [], 2); await sleep(200); // double-click selects the word
    await key('C', CLIP); await sleep(300);
    const copied = await R('return window.textmason.invoke("clipboard:read")');
    return (pasted && copied === 'copy-me-77') || { pasted, copied };
  });

  await step('Terminal: resizing the panel resizes the PTY (stty size)', async () => {
    const before = await R('return document.querySelectorAll(".xterm-view.active .xterm-rows > div").length');
    await R('document.documentElement.style.setProperty("--panel-h", "420px"); return true'); await sleep(600);
    const after = await R('return document.querySelectorAll(".xterm-view.active .xterm-rows > div").length');
    await focusTerm(); await type(`clear; ${sh.size}\n`);
    const ok = after > before && await until(`${rows.replace('return ', 'return (')}).split("\\n").some((l) => l.trim().startsWith("${after} "))`, 5000);
    return ok || { before, after, screen: await screen() };
  });

  await step('Terminal: clicking file:line output opens the file at that line', async () => {
    // sendInputEvent typing reaches xterm lower-cased, so the target file has a lower-case name
    // Windows: shells report no working directory (no /proc, PowerShell sends no OSC 7), so links resolve against the
    // folder the terminal started in; the file goes there instead of into a folder reached with cd.
    const dir = WIN ? FX : FX + '-term'; const file = path.join(dir, 'term-link.txt');
    await R(`await window.textmason.invoke('fs:mkdir', ${JSON.stringify(dir)}); await window.textmason.invoke('fs:write', ${JSON.stringify(file)}, 'one\\ntwo\\nthree words\\n'); return true`);
    await focusTerm(); await type(`${WIN ? '' : `cd "${dir}"; `}clear; echo "see term-link.txt:3:6 here"\n`); await seen('see term-link.txt:3:6 here');
    const pt = await charPoint('term-link.txt:3:6', 4);
    await api.move(pt.x - 6, pt.y); await api.move(pt.x, pt.y); await sleep(400); await click(pt.x, pt.y); // hover registers the link, click activates it
    const opened = await until(`return wb.activeDoc()?.path === ${JSON.stringify(file)}`, 5000);
    const pos = await R('return wb.activeEditor()?.getPosition()');
    return (opened && pos.lineNumber === 3 && pos.column === 6) || { opened, pos, doc: await R('return wb.activeDoc()?.path') };
  });

  await step('Terminal: theme switch recolours the terminal', async () => {
    const bg = () => R('return [getComputedStyle(document.querySelector(".xterm-view.active .xterm-scrollable-element")).backgroundColor, getComputedStyle(document.body).getPropertyValue("--bg").trim()]');
    const prev = await R('return state.settings["workbench.theme"]');
    await R('const { saveSettings, applyTheme } = await import("/features/settings.mjs"); await saveSettings({ "workbench.theme": "textmason-light" }); applyTheme(); return true'); await sleep(300);
    const light = await bg();
    await R(`const { saveSettings, applyTheme } = await import("/features/settings.mjs"); await saveSettings({ "workbench.theme": ${JSON.stringify(prev)} }); applyTheme(); return true`);
    return light[0] === 'rgb(246, 246, 244)' || light;
  });

  await step('Terminal: second terminal, shell list, kill ends the PTY and removes the tab', async () => {
    const shells = await R('return (await window.textmason.invoke("pty:info")).shells.length');
    await R('await registry.run("terminal.new"); return true');
    await until('return document.querySelectorAll("#term-select option").length >= 2');
    const id = await R('return +document.getElementById("term-select").value');
    await focusTerm(); await type(sh.background + '\n'); await seen('bg-started');
    const n = await R('return document.querySelectorAll("#term-select option").length');
    const btn = await R('const r = document.querySelector("[data-panel=terminal] button[title=\'Kill Terminal\']").getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }');
    await click(btn.x, btn.y);
    const gone = await until(`return document.querySelectorAll("#term-select option").length === ${n - 1} && !(await window.textmason.invoke("pty:write", ${id}, ""))`, 5000);
    return (shells >= 1 && gone) || { shells, n, id, gone };
  });

  await step('Terminal: Ctrl+` from the focused terminal hides the panel and returns focus to the editor', async () => {
    await R('const d = wb.newUntitled({ text: "x" }); wb.showDoc(d.id); return true');
    await R('await registry.run("terminal.toggle"); return true'); await sleep(300);
    const focused = await R('return !!document.activeElement?.closest(".xterm")');
    await key('`', [CTRL]); await sleep(300);
    const r = await R('return { hidden: document.body.classList.contains("no-panel"), editor: !!document.activeElement?.closest(".monaco-editor") }');
    return (focused && r.hidden && r.editor) || { focused, ...r };
  });
};
