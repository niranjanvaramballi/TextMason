// UAT: Language Server Protocol client against the real TypeScript language server (typescript-language-server
// or TypeScript 7 `tsc --lsp`, whichever is on PATH): completion, hover, go to definition across files,
// diagnostics, rename across two files (one of them closed).
export default async ({ step, R, key, type, sleep, until, fs, path, CTRL }) => {
  const dir = fs.mkdtempSync(path.join((await import('node:os')).tmpdir(), 'tm-uat-lsp-'));
  const LIB = path.join(dir, 'lib.ts'); const MAIN = path.join(dir, 'main.ts');
  fs.writeFileSync(path.join(dir, 'tsconfig.json'), '{ "compilerOptions": { "strict": true } }\n');
  fs.writeFileSync(LIB, 'export function greet(name: string): string {\n  return "hi " + name;\n}\n');
  fs.writeFileSync(MAIN, 'import { greet } from "./lib";\nconst n: number = greet("a");\nconsole.log(n);\n');
  const J = JSON.stringify;
  const servers = () => R("return window.textmason.invoke('lsp:servers').then((s) => s.running.map((x) => x.name + ':' + x.state))");

  await step('LSP: opening a .ts file starts a TypeScript server and shows it in the status bar', async () => {
    await R(`await a.openFolder(${J(dir)}); await wb.openAndShow(${J(LIB)}); await wb.openAndShow(${J(MAIN)}); return true`);
    const ok = await until("return [...document.querySelectorAll('#statusbar .sb')].some((n) => /\\{ \\} (typescript|tsgo)$/.test(n.textContent))", 30000);
    return ok || { servers: await servers(), sb: await R("return document.getElementById('statusbar').innerText") };
  });

  await step('LSP: diagnostics become Monaco markers and the Problems count (built-in TS checker off)', async () => {
    const ok = await until(`return monaco.editor.getModelMarkers({ owner: 'lsp', resource: monaco.Uri.file(${J(MAIN)}) }).some((m) => /not assignable to type 'number'/.test(m.message))`, 30000);
    await sleep(1500);
    const r = await R(`return { ts: monaco.editor.getModelMarkers({ owner: 'typescript' }).length, sb: [...document.querySelectorAll('#statusbar .sb')].map((n) => n.textContent).find((t) => t.startsWith('⊗')) }`);
    if (!ok || r.ts !== 0 || !/⊗ [1-9]/.test(r.sb)) return { ok, ...r };
    await R("await registry.run('lsp.showProblems'); return true");
    return R("return document.querySelector('#panel-body .pview.active').innerText.includes('not assignable')");
  });

  await step('LSP: completion list comes from the server (typed with the keyboard)', async () => {
    await R('const ed = wb.activeEditor(); const m = ed.getModel(); ed.setPosition({ lineNumber: 4, column: 1 }); ed.focus(); return true');
    await type('greet("b").toUpp');
    await key('Space', [CTRL]);
    const ok = await until("return [...document.querySelectorAll('.suggest-widget .monaco-list-row')].some((r) => r.textContent.includes('toUpperCase'))", 15000);
    await key('Enter');
    return (ok && await until("return wb.activeEditor().getModel().getLineContent(4).startsWith('greet(\"b\").toUpperCase')")) || R("return wb.activeEditor().getModel().getLineContent(4)");
  });

  await step('LSP: hover shows the signature from the server', async () => {
    await R('const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 2, column: 21 }); ed.focus(); ed.trigger("uat", "editor.action.showHover"); return true');
    return (await until("return [...document.querySelectorAll('.monaco-hover')].some((h) => h.textContent.includes('greet(name: string): string'))", 15000)) || R("return [...document.querySelectorAll('.monaco-hover')].map((h) => h.textContent).join('|')");
  });

  await step('LSP: F12 goes to the definition in the other file', async () => {
    await key('Escape');
    await R('const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 2, column: 21 }); ed.focus(); return true');
    await key('F12');
    return (await until(`return wb.activeDoc()?.path === ${J(LIB)} && wb.activeEditor().getPosition().lineNumber === 1`, 15000)) || R('return [wb.activeDoc()?.path, wb.activeEditor().getPosition()]');
  });

  await step('LSP: Shift+F12 lists references in the Results panel; workspace symbols; log channel', async () => {
    await R(`await wb.openAndShow(${J(MAIN)}); const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 2, column: 7 }); ed.focus(); return true`);
    await key('F12', ['shift']);
    const refs = await until("const { results } = await import('/features/panel.mjs'); return /2 reference\\(s\\) to n in 1 file/.test(results.el.innerText)", 10000);
    const syms = await R("return (await window.textmason.invoke('lsp:workspaceSymbol', 'gree')).length");
    await R("await registry.run('lsp.showLog'); return true");
    const log = await R("return document.querySelector('#panel-body .pview.active').innerText.includes('Language Servers')");
    return (refs && log && syms > 0) || { refs, syms, log, panel: await R("const { results } = await import('/features/panel.mjs'); return results.el.innerText.slice(0, 300)") };
  });

  await step('LSP: F2 renames across two files (open document undoable, closed file written on disk)', async () => {
    await R(`await wb.openAndShow(${J(LIB)}); const d = wb.findDocByPath(${J(MAIN)}); await wb.closeDoc(d.id, undefined, { force: true }); return true`);
    await until(`return wb.activeDoc()?.path === ${J(LIB)} && !wb.findDocByPath(${J(MAIN)})`);
    await R('const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 1, column: 18 }); ed.focus(); return true');
    await key('F2'); await sleep(600);
    await key('A', [CTRL]); await type('welcome'); await key('Enter');
    const ok = await until("return wb.activeEditor().getModel().getValue().includes('function welcome(')", 15000) && await until(`return (await window.textmason.invoke('fs:readText', ${J(MAIN)})).includes('welcome("a")')`, 5000);
    if (!ok) return { lib: await R('return wb.activeEditor().getModel().getValue()'), main: fs.readFileSync(MAIN, 'utf8') };
    await key('Z', [CTRL]);
    return (await R("return wb.activeEditor().getModel().getValue().includes('function greet(')")) || 'undo did not revert the rename';
  });

  await step('LSP: stopping the server clears its markers and status', async () => {
    await R("const s = (await window.textmason.invoke('lsp:servers')).running; for (const x of s) await window.textmason.invoke('lsp:stop', x.key); return true");
    const ok = await until("return !monaco.editor.getModelMarkers({ owner: 'lsp' }).length", 8000) && await until("return ![...document.querySelectorAll('#statusbar .sb')].some((n) => n.style.display !== 'none' && n.textContent.startsWith('{ }'))", 8000);
    fs.rmSync(dir, { recursive: true, force: true });
    return ok || R("return { m: monaco.editor.getModelMarkers({ owner: 'lsp' }).map((m) => m.resource.path + m.message), sb: [...document.querySelectorAll('#statusbar .sb')].filter((n) => n.style.display !== 'none').map((n) => n.textContent) }");
  });
};
