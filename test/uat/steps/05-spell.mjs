// UAT: spell check underlines unknown words in prose and in code comments only; quick fix suggests; add to dictionary.
export default async ({ step, R, until }) => {
  const markers = (id) => `monaco.editor.getModelMarkers({ owner: 'textmason-spell', resource: wb.docs.get(${id}).model.uri }).map((m) => wb.docs.get(${id}).model.getValueInRange(m))`;
  await step('Spell check: prose and code comments are checked, identifiers are not', async () => {
    const r = await R(`const md = wb.newUntitled({ text: 'This sentense has a typo.\\n', language: 'markdown' }); wb.showDoc(md.id);
      await new Promise((r) => setTimeout(r, 1500)); const inProse = ${markers('md.id')};
      const js = wb.newUntitled({ text: 'const recieveCount = 1; // we recieve data\\nlet s = "definately";\\n', language: 'javascript' }); wb.showDoc(js.id);
      await new Promise((r) => setTimeout(r, 1500)); const inCode = ${markers('js.id')}; return { a: inProse, b: inCode }`);
    return (JSON.stringify(r.a) === '["sentense"]' && JSON.stringify(r.b) === '["recieve","definately"]') || r;
  });
  await step('Spell check: suggestions and Add to Dictionary remove the underline', async () => {
    const r = await R(`const d = wb.newUntitled({ text: 'Flurbix is a sentense.\\n', language: 'plaintext' }); wb.showDoc(d.id); await new Promise((r) => setTimeout(r, 1500));
      const sug = await window.textmason.invoke('spell:suggest', 'sentense');
      wb.activeEditor().setPosition({ lineNumber: 1, column: 3 }); await registry.run('spell.addWord'); await new Promise((r) => setTimeout(r, 900));
      return { sug: sug.includes('sentence'), left: ${markers('d.id')} }`);
    return (r.sug && JSON.stringify(r.left) === '["sentense"]') || r;
  });
  await step('Spell check: closing a file drops its underlines', async () => {
    const r = await R(`const d = wb.newUntitled({ text: 'A sentense here.\\n', language: 'plaintext' }); wb.showDoc(d.id); await new Promise((r) => setTimeout(r, 1500));
      const uri = d.model.uri; const before = monaco.editor.getModelMarkers({ owner: 'textmason-spell', resource: uri }).length; await wb.closeDoc(d.id, undefined, { force: true }); await new Promise((r) => setTimeout(r, 300));
      return { before, after: monaco.editor.getModelMarkers({ owner: 'textmason-spell', resource: uri }).length }`);
    return (r.before === 1 && r.after === 0) || r;
  });
  await step('Spell check: toggle off clears underlines', async () => {
    await R(`await registry.run('spell.toggle'); return true`);
    const cleared = await until(`return monaco.editor.getModelMarkers({ owner: 'textmason-spell' }).length === 0`, 8000); // the setting is saved through main first
    const left = await R(`const ms = monaco.editor.getModelMarkers({ owner: 'textmason-spell' }); const n = ms.length ? { n: ms.length, on: state.settings['spell.enabled'], uris: [...new Set(ms.map((m) => m.resource.toString()))], words: ms.map((m) => m.message).slice(0, 3) } : 0; await registry.run('spell.toggle'); return n`);
    return cleared || left;
  });
};
