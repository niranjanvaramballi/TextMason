// Minimal language server for tests. Language: words; `bad` is an error, `def NAME` declares NAME.
// Env: FAKE_LSP_INIT_FAIL=1 (initialize error), FAKE_LSP_SYNC=1|2 (full/incremental), FAKE_LSP_PULL=1 (pull diagnostics instead of publishing), FAKE_LSP_CRASH_FILE=<path> (exit(3) while that file exists).
import fs from 'node:fs';

const docs = new Map(); // uri -> text
const sync = Number(process.env.FAKE_LSP_SYNC || 2); const pull = !!process.env.FAKE_LSP_PULL;
let seq = 0; const waiting = new Map();
let buf = Buffer.alloc(0);

const send = (msg) => { const body = Buffer.from(JSON.stringify({ jsonrpc: '2.0', ...msg })); process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`); process.stdout.write(body); };
const ask = (method, params) => new Promise((resolve) => { const id = `s${++seq}`; waiting.set(id, resolve); send({ id, method, params }); });

process.stdin.on('data', (d) => {
  buf = Buffer.concat([buf, d]);
  for (;;) {
    const end = buf.indexOf('\r\n\r\n'); if (end < 0) return;
    const len = Number(/Content-Length: (\d+)/i.exec(buf.subarray(0, end).toString())[1]);
    if (buf.length < end + 4 + len) return;
    const msg = JSON.parse(buf.subarray(end + 4, end + 4 + len).toString('utf8'));
    buf = buf.subarray(end + 4 + len);
    handle(msg);
  }
});
process.stdin.on('end', () => process.exit(0));

const lines = (t) => t.split(/\r\n|\r|\n/);
function wordAt(text, { line, character }) {
  const l = lines(text)[line] || '';
  let s = character, e = character;
  while (s > 0 && /\w/.test(l[s - 1])) s--;
  while (e < l.length && /\w/.test(l[e])) e++;
  return { word: l.slice(s, e), range: { start: { line, character: s }, end: { line, character: e } } };
}
function occurrences(text, word) {
  const out = [];
  lines(text).forEach((l, line) => { const re = new RegExp(`\\b${word}\\b`, 'g'); let m; while ((m = re.exec(l))) out.push({ start: { line, character: m.index }, end: { line, character: m.index + word.length } }); });
  return out;
}
function applyChange(text, c) {
  if (!c.range) return c.text;
  const ls = lines(text); const off = (p) => ls.slice(0, p.line).reduce((a, l) => a + l.length + 1, 0) + p.character;
  return text.slice(0, off(c.range.start)) + c.text + text.slice(off(c.range.end));
}
const diagnose = (uri) => occurrences(docs.get(uri), 'bad').map((range) => ({ range, severity: 1, source: 'fake', message: 'bad word' }));
function publish(uri) {
  if (pull) return;
  const diagnostics = diagnose(uri);
  send({ method: 'textDocument/publishDiagnostics', params: { uri, diagnostics } });
}
function declaration(word) {
  for (const [uri, text] of docs) { const r = occurrences(text, word).find((x) => (lines(text)[x.start.line] || '').slice(0, x.start.character).endsWith('def ')); if (r) return { uri, range: r }; }
  return null;
}

async function handle(msg) {
  if (msg.id !== undefined && !msg.method) { waiting.get(msg.id)?.(msg.result ?? msg.error); waiting.delete(msg.id); return; }
  const p = msg.params || {}; const reply = (result) => send({ id: msg.id, result });
  const doc = p.textDocument && docs.get(p.textDocument.uri);
  switch (msg.method) {
    case 'initialize': if (process.env.FAKE_LSP_INIT_FAIL) return send({ id: msg.id, error: { code: -32603, message: 'no toolchain' } });
      return reply({ capabilities: {
      textDocumentSync: { openClose: true, change: sync, save: { includeText: true } },
      completionProvider: { triggerCharacters: ['.'], resolveProvider: true }, hoverProvider: true, definitionProvider: true, referencesProvider: true,
      renameProvider: { prepareProvider: true }, documentSymbolProvider: true, workspaceSymbolProvider: true, documentFormattingProvider: true,
      documentHighlightProvider: true, ...(pull ? { diagnosticProvider: { interFileDependencies: false, workspaceDiagnostics: false } } : {}), codeActionProvider: { resolveProvider: true }, signatureHelpProvider: { triggerCharacters: ['('] }, executeCommandProvider: { commands: ['test'] },
    }, serverInfo: { name: 'fake' } });
    case 'initialized': return send({ method: 'window/logMessage', params: { type: 3, message: `fake server ready, root ${process.cwd()}` } });
    case 'workspace/didChangeConfiguration': return send({ method: 'window/logMessage', params: { type: 3, message: 'settings ' + JSON.stringify(p.settings) } });
    case 'textDocument/didOpen':
      if (process.env.FAKE_LSP_CRASH_FILE && fs.existsSync(process.env.FAKE_LSP_CRASH_FILE)) process.exit(3);
      docs.set(p.textDocument.uri, p.textDocument.text); return publish(p.textDocument.uri);
    case 'textDocument/didChange': docs.set(p.textDocument.uri, p.contentChanges.reduce(applyChange, docs.get(p.textDocument.uri))); return publish(p.textDocument.uri);
    case 'textDocument/didSave': return send({ method: 'window/logMessage', params: { type: 3, message: `saved ${p.text?.length}` } });
    case 'textDocument/didClose': docs.delete(p.textDocument.uri); return undefined;
    case 'textDocument/completion': return reply({ isIncomplete: false, items: [...new Set(docs.get(p.textDocument.uri).match(/\w+/g) || [])].map((w) => ({ label: w, kind: 6, data: w })).concat([{ label: 'snip', kind: 15, insertText: 'snip(${1:x})', insertTextFormat: 2 }]) });
    case 'completionItem/resolve': return reply({ ...p, detail: 'detail of ' + p.label, documentation: { kind: 'markdown', value: `**${p.label}**` } });
    case 'textDocument/hover': { const w = wordAt(doc, p.position); return reply(w.word ? { contents: { kind: 'markdown', value: `**${w.word}** (fake)` }, range: w.range } : null); }
    case 'textDocument/signatureHelp': return reply({ signatures: [{ label: 'f(a, b)', parameters: [{ label: [2, 3] }, { label: 'b' }] }], activeSignature: 0, activeParameter: 1 });
    case 'textDocument/definition': return reply(declaration(wordAt(doc, p.position).word));
    case 'textDocument/references': { const w = wordAt(doc, p.position).word; return reply([...docs].flatMap(([uri, t]) => occurrences(t, w).map((range) => ({ uri, range })))); }
    case 'textDocument/documentHighlight': return reply(occurrences(doc, wordAt(doc, p.position).word).map((range) => ({ range, kind: 1 })));
    case 'textDocument/documentSymbol': return reply(lines(doc).flatMap((l, line) => { const m = /def (\w+)/.exec(l); return m ? [{ name: m[1], kind: 12, range: { start: { line, character: 0 }, end: { line, character: l.length } }, selectionRange: { start: { line, character: m.index + 4 }, end: { line, character: m.index + 4 + m[1].length } } }] : []; }));
    case 'workspace/symbol': return reply([...docs].flatMap(([uri, t]) => [...t.matchAll(/def (\w+)/g)].filter((m) => m[1].includes(p.query)).map((m) => ({ name: m[1], kind: 12, location: { uri, range: occurrences(t, m[1])[0] } }))));
    case 'textDocument/diagnostic':
      if (doc.includes('PULLFAIL')) return send({ id: msg.id, error: { code: -32802, message: 'server cancelled' } });
      return reply(p.previousResultId === doc ? { kind: 'unchanged', resultId: doc } : { kind: 'full', resultId: doc, items: diagnose(p.textDocument.uri) });
    case 'textDocument/prepareRename': { const w = wordAt(doc, p.position); return reply(w.word ? { range: w.range, placeholder: w.word } : null); }
    case 'textDocument/rename': { const w = wordAt(doc, p.position).word; const changes = {}; for (const [uri, t] of docs) { const r = occurrences(t, w); if (r.length) changes[uri] = r.map((range) => ({ range, newText: p.newName })); } return reply({ changes }); }
    case 'textDocument/formatting': return reply(lines(doc).flatMap((l, line) => (/\s+$/.test(l) ? [{ range: { start: { line, character: l.replace(/\s+$/, '').length }, end: { line, character: l.length } }, newText: '' }] : [])));
    case 'textDocument/codeAction': return reply((p.context.diagnostics || []).map((d) => ({ title: 'Replace bad with good', kind: 'quickfix', diagnostics: [d], data: { uri: p.textDocument.uri, range: d.range } })));
    case 'codeAction/resolve': return reply({ ...p, edit: { documentChanges: [{ textDocument: { uri: p.data.uri, version: null }, edits: [{ range: p.data.range, newText: 'good' }] }] } });
    case 'workspace/executeCommand': {
      const a = p.arguments || [];
      if (p.command === 'configuration') return reply(await ask('workspace/configuration', { items: [{ section: a[0] }, {}] }));
      if (p.command === 'applyEdit') return reply(await ask('workspace/applyEdit', { edit: a[0] }));
      if (p.command === 'showMessageRequest') return reply(await ask('window/showMessageRequest', { type: 3, message: 'Pick', actions: [{ title: 'A' }] }));
      if (p.command === 'register') { await ask('client/registerCapability', { registrations: [{ id: 'r1', method: 'workspace/didChangeWatchedFiles' }] }); await ask('window/workDoneProgress/create', { token: 'p1' }); send({ method: '$/progress', params: { token: 'p1', value: { kind: 'begin', title: 'Indexing' } } }); return reply(await ask('client/unregisterCapability', { unregisterations: [{ id: 'r1', method: 'workspace/didChangeWatchedFiles' }] })); }
      if (p.command === 'refresh') return reply(await ask('workspace/diagnostic/refresh', null));
      if (p.command === 'unknown') return reply(await ask('custom/thing', {}));
      if (p.command === 'showMessage') { send({ method: 'window/showMessage', params: { type: 2, message: 'hello' } }); send({ method: 'window/logMessage', params: { type: 1, message: 'an error line' } }); send({ method: 'telemetry/event', params: {} }); return reply(true); }
      if (p.command === 'garbage') { process.stdout.write('Content-Type: x\r\n\r\n'); process.stdout.write('Content-Length: 3\r\n\r\n{{{'); send({ id: 999999, result: 'orphan' }); return reply(true); }
      if (p.command === 'fail') return send({ id: msg.id, error: { code: -32001, message: 'command failed' } });
      if (p.command === 'hang') return undefined;
      if (p.command === 'huge') return process.stdout.write('Content-Length: 999999999999\r\n\r\n{');
      if (p.command === 'crash') process.exit(5);
      return reply(null);
    }
    case 'shutdown': return process.env.FAKE_LSP_HANG_SHUTDOWN ? undefined : reply(null);
    case 'exit': return process.exit(0);
    default: if (msg.id !== undefined) send({ id: msg.id, error: { code: -32601, message: 'unknown ' + msg.method } });
  }
}
