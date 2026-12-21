// UAT: extensions — install both samples through commands with path arguments, run the sample command,
// status bar item, completion provider, declarative TOML language and snippets, disable, uninstall.
import zlib from 'node:zlib';

const TOML = 'textmason-samples.toml-language';
const WCP = 'textmason-samples.word-count-plus';

function zipFolder(fs, path, dir, prefix) {
  const locals = []; const cens = []; let off = 0;
  const walk = (d, rel) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const r = rel ? `${rel}/${e.name}` : e.name; if (e.isDirectory()) { walk(path.join(d, e.name), r); continue; }
      const data = fs.readFileSync(path.join(d, e.name)); const n = Buffer.from(prefix + r); const comp = zlib.deflateRawSync(data); const crc = zlib.crc32(data);
      const lh = Buffer.alloc(30); lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(0x800, 6); lh.writeUInt16LE(8, 8); lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(comp.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(n.length, 26);
      const ch = Buffer.alloc(46); ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(0x800, 8); ch.writeUInt16LE(8, 10); ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(comp.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(n.length, 28); ch.writeUInt32LE(off, 42);
      locals.push(lh, n, comp); cens.push(ch, n); off += 30 + n.length + comp.length;
    }
  };
  walk(dir, '');
  const cd = Buffer.concat(cens); const end = Buffer.alloc(22); end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(cens.length / 2, 8); end.writeUInt16LE(cens.length / 2, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...locals, cd, end]);
}

export default async ({ step, R, key, type, sleep, until, J, CTRL, text, closeAll, fs, path }) => {
  const samples = path.resolve('docs', 'examples', 'extensions');
  const installed = () => R('return (await window.textmason.invoke("ext:list")).map((x) => x.id)');
  /** Run an install command with a path argument and accept the confirmation overlay; returns the overlay text. */
  const installVia = async (command, p, id) => {
    await R(`window.__extInstall = registry.run(${JSON.stringify(command)}, ${JSON.stringify(p)}); return true`);
    if (!(await until('return !!document.querySelector(".ext-confirm")'))) return { noConfirm: true };
    const shown = await R('return document.querySelector(".ext-confirm").innerText');
    await R('document.querySelector(".ext-confirm .btn.primary").click(); await window.__extInstall; return true');
    return (await until(`return (await window.textmason.invoke("ext:list")).some((x) => x.id === ${JSON.stringify(id)})`)) ? shown : { notInstalled: await installed() };
  };

  await step('FR-EXT-01 install TOML Language from a folder: confirmation overlay lists permissions', async () => {
    const shown = await installVia('extensions.installFromFolder', path.join(samples, 'toml-language'), TOML);
    return (typeof shown === 'string' && /Install TOML Language 1\.0\.0\?/.test(shown) && /No special permissions/.test(shown) && /declarative/.test(shown)) || shown;
  });
  await step('FR-EXT-02 install Word Count Plus from a .zip (code extension warning shown)', async () => {
    const zip = J('word-count-plus.zip'); fs.writeFileSync(zip, zipFolder(fs, path, path.join(samples, 'word-count-plus'), 'word-count-plus/'));
    const shown = await installVia('extensions.installFromZip', zip, WCP);
    return (typeof shown === 'string' && /cannot fully sandbox/.test(shown)) || shown;
  });
  await step('FR-EXT-03 a .toml file gets language id toml and the contributed grammar', async () => {
    fs.writeFileSync(J('sample.toml'), '# config\n[package]\nname = "demo"\nversion = 3\n');
    await R(`await wb.openAndShow(${JSON.stringify(J('sample.toml'))}); return true`);
    const lang = await R('return wb.activeDoc().language');
    const tokens = await R('return monaco.editor.tokenize("[package]\\nname = 1", "toml").flat().map((t) => t.type)');
    await R('wb.activeEditor().setPosition({ lineNumber: 3, column: 1 }); await registry.run("editor.action.commentLine"); return true');
    const commented = (await text()).split('\n')[2] === '# name = "demo"';
    return (lang === 'toml' && tokens.includes('type.toml') && tokens.includes('attribute.name.toml') && commented) || { lang, tokens, commented };
  });
  await step('FR-EXT-04 TOML snippets are offered by completion', async () => {
    await R('const d = wb.newUntitled({ language: "toml" }); wb.showDoc(d.id); wb.activeEditor().focus(); return true');
    await type('tabl'); await key('Space', [CTRL]);
    const ok = await until('return /table/.test(document.querySelector(".suggest-widget.visible")?.innerText || "")');
    const shown = await R('return document.querySelector(".suggest-widget")?.innerText || ""'); await key('Escape');
    return ok || shown;
  });
  await step('FR-EXT-05 run the sample command (extension host round trip)', async () => {
    await R('const d = wb.newUntitled({ text: "one two three four five", language: "plaintext" }); wb.showDoc(d.id); return true');
    await sleep(600); // document mirror is debounced
    const n = await R('return await registry.run("wordCountPlus.count")');
    const toast = await until('return [...document.querySelectorAll(".toast")].some((t) => /Word Count Plus: 5 words/.test(t.innerText))');
    return (n === 5 && toast) || { n, toasts: await R('return [...document.querySelectorAll(".toast")].map((t) => t.innerText)') };
  });
  await step('FR-EXT-06 the sample status bar item is visible and follows edits', async () => {
    const vis = await until('const n = document.querySelector("#statusbar [data-ext-status]"); return !!n && n.offsetParent !== null && n.textContent === "Words: 5"');
    await R('const ed = wb.activeEditor(); ed.executeEdits("uat", [{ range: ed.getModel().getFullModelRange(), text: "a b c d e f g" }]); return true');
    const upd = await until('return document.querySelector("#statusbar [data-ext-status]")?.textContent === "Words: 7"');
    return (vis && upd) || await R('return document.querySelector("#statusbar [data-ext-status]")?.outerHTML || "none"');
  });
  await step('FR-EXT-07 completion items come from the sample provider', async () => {
    await R('const d = wb.newUntitled({ text: "Extension extensible extensions\\nexte", language: "plaintext" }); wb.showDoc(d.id); const ed = wb.activeEditor(); ed.updateOptions({ wordBasedSuggestions: "off" }); ed.setPosition({ lineNumber: 2, column: 5 }); ed.focus(); return true');
    await sleep(400); await key('Space', [CTRL]);
    const ok = await until('const t = document.querySelector(".suggest-widget.visible")?.innerText || ""; return /extensible/.test(t) && /extensions/.test(t)');
    const shown = await R('return document.querySelector(".suggest-widget")?.innerText || ""');
    await key('Escape'); await R('wb.activeEditor().updateOptions({ wordBasedSuggestions: "matchingDocuments" }); return true');
    return ok || shown;
  });
  await step('FR-EXT-08 Extensions view lists both extensions with status and details', async () => {
    await R('await registry.run("view.extensions"); return true'); await sleep(200);
    const btn = await R('return document.querySelector("#activitybar [data-view=extensions]").classList.contains("active")');
    await R(`if (!document.querySelector('[data-ext="${WCP}"].selected')) document.querySelector('[data-ext="${WCP}"]').click(); return true`); await sleep(200);
    const body = await R('return document.getElementById("sidebar-body").innerText');
    return (btn && /TOML Language/.test(body) && /Word Count Plus/.test(body) && /active/.test(body) && /wordCountPlus\.count/.test(body) && /onStartup/.test(body)) || { btn, body: body.slice(0, 400) };
  });
  await step('FR-EXT-09 disabling the extension removes its command and status bar item', async () => {
    await R(`await registry.run("extensions.disable", ${JSON.stringify(WCP)}); return true`);
    const gone = await until('return !registry.has("wordCountPlus.count") && !document.querySelector("#statusbar [data-ext-status]")');
    const listed = await R(`return (await window.textmason.invoke("ext:list")).find((x) => x.id === ${JSON.stringify(WCP)}).enabled`);
    return (gone && listed === false) || { gone, listed };
  });
  await step('FR-EXT-10 uninstall both extensions', async () => {
    await R(`await registry.run("extensions.uninstall", ${JSON.stringify(WCP)}); await registry.run("extensions.uninstall", ${JSON.stringify(TOML)}); return true`);
    const empty = await until('return (await window.textmason.invoke("ext:list")).length === 0');
    const dir = path.join(process.env.TEXTMASON_USER_DATA || '', 'extensions');
    const folders = fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => !f.startsWith('.') && f !== 'extensions.json') : [];
    await until('return /No extensions installed/.test(document.getElementById("sidebar-body").innerText)'); // the view redraws after the list event
    const body = await R('return document.getElementById("sidebar-body").innerText');
    await closeAll();
    return (empty && folders.length === 0 && /No extensions installed/.test(body)) || { empty, folders, body: body.slice(0, 200) };
  });
};
