// Unit tests: LSP framing, URIs, UTF-16 positions, edit application, presets, root detection, PATH lookup.
import test from 'node:test';
import assert from 'node:assert/strict';
import path from 'node:path';
import * as L from '../src/core/lspProtocol.mjs';
import fs from 'node:fs';
import os from 'node:os';
import { which, spawnSpec, findRoot, globalTsserver, workspaceTsserver, pathKey, realPath } from '../src/main/lsp.mjs';

const bytes = (s) => new TextEncoder().encode(s);
const frame = (obj) => { const b = JSON.stringify(obj); return `Content-Length: ${bytes(b).length}\r\n\r\n${b}`; };

test('framing: encodeMessage counts UTF-8 bytes for multi-byte text', () => {
  const msg = { jsonrpc: '2.0', method: 'x', params: { t: 'héllo 😀 日本' } };
  const out = new TextDecoder().decode(L.encodeMessage(msg));
  const [head, body] = out.split('\r\n\r\n');
  assert.equal(head, `Content-Length: ${bytes(body).length}`);
  assert.notEqual(bytes(body).length, body.length);
  assert.deepEqual(JSON.parse(body), msg);
});

test('framing: partial chunks, several messages per chunk, chunks split inside a multi-byte character', () => {
  const got = []; const r = new L.MessageReader((m) => got.push(m));
  const all = bytes(frame({ id: 1, result: 'ä😀' }) + frame({ id: 2, result: 'b' }) + frame({ id: 3, result: '日本語' }));
  for (let i = 0; i < all.length; i += 3) r.feed(all.subarray(i, i + 3)); // splits headers, bodies and code points
  assert.deepEqual(got.map((m) => m.result), ['ä😀', 'b', '日本語']);
  got.length = 0; r.feed(all); // all at once
  assert.deepEqual(got.map((m) => m.id), [1, 2, 3]);
  got.length = 0; r.feed(bytes('Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: 2\r\n\r\n{}'));
  assert.deepEqual(got, [{}]);
});

test('framing: bad header and bad JSON are reported and skipped', () => {
  const got = []; const errs = []; const r = new L.MessageReader((m) => got.push(m), (e) => errs.push(e.message));
  r.feed(bytes('X-Foo: 1\r\n\r\n' + 'Content-Length: 3\r\n\r\n{{{' + frame({ ok: 1 })));
  assert.deepEqual(got, [{ ok: 1 }]); assert.equal(errs.length, 2); assert.match(errs[0], /Content-Length/);
  new L.MessageReader(() => {}).feed(bytes(frame({ a: 1 }).replace('{"a":1}', '{"a":2}'))); // default onError is harmless
  const r2 = new L.MessageReader(() => {}); r2.feed(bytes('Content-Length: 3\r\n\r\n{{{')); // default onError
});

test('framing: never throws — non-object bodies, onMessage errors, oversized messages (fatal, reader stops)', () => {
  const got = []; const errs = [];
  const r = new L.MessageReader((m) => { if (m.boom) throw new Error('handler failed'); got.push(m); }, (e) => errs.push(e));
  r.feed(bytes('Content-Length: 4\r\n\r\nnull' + frame([1]) + frame({ boom: 1 }) + frame({ ok: 1 })));
  assert.deepEqual(got, [{ ok: 1 }]); assert.deepEqual(errs.map((e) => e.message), ['LSP message is not an object', 'LSP message is not an object', 'handler failed']);
  const errs2 = []; const r2 = new L.MessageReader((m) => got.push(m), (e) => errs2.push(e), 10);
  r2.feed(bytes('Content-Length: 11\r\n\r\n')); r2.feed(bytes(frame({ a: 1 })));
  assert.equal(errs2.length, 1); assert.equal(errs2[0].fatal, true); assert.match(errs2[0].message, /exceeds/);
  assert.equal(L.MAX_MESSAGE_BYTES, 256 * 1024 * 1024);
});

test('URIs: POSIX, Windows drive, UNC and escaping round trip', () => {
  assert.equal(L.pathToUri('/home/a b/x#1.ts'), 'file:///home/a%20b/x%231.ts');
  assert.equal(L.uriToPath('file:///home/a%20b/x%231.ts', 'linux'), '/home/a b/x#1.ts');
  assert.equal(L.pathToUri('C:\\Users\\me\\a.ts'), 'file:///C:/Users/me/a.ts');
  assert.equal(L.uriToPath('file:///C:/Users/me/a.ts', 'win32'), 'C:\\Users\\me\\a.ts');
  assert.equal(L.uriToPath('file:///c%3A/Users/me/a.ts', 'win32'), 'c:\\Users\\me\\a.ts');
  assert.equal(L.pathToUri('\\\\server\\share\\f.txt'), 'file://server/share/f.txt');
  assert.equal(L.pathToUri('\\\\server'), 'file://server/');
  assert.equal(L.uriToPath('file://server/share/f.txt', 'win32'), '\\\\server\\share\\f.txt');
  assert.equal(L.uriToPath('file://server/share/f.txt', 'linux'), '//server/share/f.txt');
  assert.equal(L.uriToPath('untitled:Untitled-1', 'linux'), null);
  assert.equal(L.uriToPath('file:///a/%zz', 'linux'), null);
  assert.equal(L.uriToPath('file://[bad', 'linux'), null);
  assert.equal(L.uriToPath(null, 'linux'), null);
});

test('positions: UTF-16 code units (surrogate pairs count 2), CRLF/CR/LF, clamping', () => {
  const text = 'a😀b\r\nxyz\rq\n';
  assert.equal(L.offsetAt(text, { line: 0, character: 3 }), 3); // after the emoji (2 code units)
  assert.equal(text.slice(L.offsetAt(text, { line: 0, character: 3 }), 4), 'b');
  assert.equal(L.offsetAt(text, { line: 0, character: 99 }), 4, 'clamped before CRLF');
  assert.equal(L.offsetAt(text, { line: 1, character: 1 }), 7);
  assert.equal(L.offsetAt(text, { line: 1, character: 50 }), 9, 'clamped before CR');
  assert.equal(L.offsetAt(text, { line: 2, character: 1 }), 11);
  assert.equal(L.offsetAt(text, { line: 3, character: 0 }), 12);
  assert.equal(L.offsetAt(text, { line: 9, character: 0 }), text.length);
  assert.equal(L.offsetAt(text, { line: -1, character: 0 }), 0);
  assert.equal(L.offsetAt('ab', { line: 0, character: -4 }), 0);
  assert.deepEqual(L.positionAt(text, 3), { line: 0, character: 3 });
  assert.deepEqual(L.positionAt(text, 8), { line: 1, character: 2 });
  assert.deepEqual(L.positionAt(text, 999), { line: 3, character: 0 });
  assert.deepEqual(L.positionAt(text, -5), { line: 0, character: 0 });
  const range = { startLineNumber: 2, startColumn: 3, endLineNumber: 4, endColumn: 1 };
  assert.deepEqual(L.fromLspRange(L.toLspRange(range)), range);
  assert.deepEqual(L.toLspPosition({ lineNumber: 1, column: 4 }), { line: 0, character: 3 });
});

test('edits: applyTextEdits uses original positions, keeps order of inserts at one point, rejects overlaps', () => {
  const R = (l1, c1, l2, c2) => ({ start: { line: l1, character: c1 }, end: { line: l2, character: c2 } });
  assert.equal(L.applyTextEdits('foo bar\nfoo', [{ range: R(1, 0, 1, 3), newText: 'baz' }, { range: R(0, 0, 0, 3), newText: 'qux' }]), 'qux bar\nbaz');
  assert.equal(L.applyTextEdits('ab', [{ range: R(0, 1, 0, 1), newText: 'X' }, { range: R(0, 1, 0, 1), newText: 'Y' }, { range: R(0, 1, 0, 2), newText: 'Z' }]), 'aXYZ');
  assert.equal(L.applyTextEdits('😀x', [{ range: R(0, 2, 0, 3), newText: 'y' }]), '😀y');
  assert.equal(L.applyTextEdits('a\r\nb', [{ range: R(0, 1, 1, 0), newText: ' ' }]), 'a b');
  assert.throws(() => L.applyTextEdits('abcd', [{ range: R(0, 0, 0, 2), newText: '' }, { range: R(0, 1, 0, 3), newText: '' }]), /Overlapping/);
  assert.equal(L.applyContentChanges('hello', [{ range: R(0, 0, 0, 1), text: 'J' }, { text: 'full' }, { range: R(0, 4, 0, 4), text: '!' }]), 'full!');
});

test('workspace edits: changes and documentChanges merge per URI; resource operations ignored', () => {
  const e = { range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, newText: 'x' };
  assert.deepEqual(L.workspaceEditEntries({ changes: { 'file:///a': [e] }, documentChanges: [{ textDocument: { uri: 'file:///a', version: 1 }, edits: [e] }, { textDocument: { uri: 'file:///b' }, edits: [e] }, { kind: 'create', uri: 'file:///c' }] }),
    [{ uri: 'file:///a', edits: [e, e] }, { uri: 'file:///b', edits: [e] }]);
  assert.deepEqual(L.workspaceEditEntries(null), []);
});

test('markdown, severities, symbol flattening, language ids', () => {
  assert.deepEqual(L.toMarkdown(null), []);
  assert.deepEqual(L.toMarkdown(''), []);
  assert.deepEqual(L.toMarkdown(['plain *md*', { language: 'ts', value: 'let x' }, { kind: 'plaintext', value: 'a*b' }, { kind: 'markdown', value: '**b**' }, { kind: 'markdown', value: '' }]),
    ['plain *md*', '```ts\nlet x\n```', 'a\\*b', '**b**']);
  assert.deepEqual(L.toMarkdown({ value: 'x' }), ['```\nx\n```']);
  assert.deepEqual(L.toMarkdown({ language: 'md', value: 'a ```` b ``` c' }), ['`````md\na ```` b ``` c\n`````']);
  assert.deepEqual([1, 2, 3, 4, 9].map(L.markerSeverity), [8, 4, 2, 1, 8]);
  assert.equal(L.SEVERITY_NAMES[2], 'warning');
  const r = (l, c) => ({ start: { line: l, character: c }, end: { line: l, character: c + 1 } });
  assert.deepEqual(L.flattenSymbols([{ name: 'B', kind: 5, range: r(4, 0), selectionRange: r(4, 6), children: [{ name: 'm', kind: 6, range: r(5, 2) }] }, { name: 'A', kind: 99, location: { uri: 'file:///x', range: r(1, 0) }, containerName: 'mod' }]),
    [{ name: 'A', kind: 'Symbol', line: 2, column: 1, depth: 0, detail: 'mod' }, { name: 'B', kind: 'Class', line: 5, column: 7, depth: 0, detail: '' }, { name: 'm', kind: 'Method', line: 6, column: 3, depth: 1, detail: '' }]);
  assert.deepEqual(L.flattenSymbols(null), []);
  assert.equal(L.lspLanguageId('typescript', '/a/b.tsx'), 'typescriptreact');
  assert.equal(L.lspLanguageId('javascript', 'C:\\a\\b.JSX'), 'javascriptreact');
  assert.equal(L.lspLanguageId('typescript', '/a/b.ts'), 'typescript');
  assert.equal(L.lspLanguageId('shell'), 'shellscript');
  assert.equal(L.COMPLETION_KINDS.length, 25); assert.equal(L.SYMBOL_KINDS.length, 26);
});

test('server configs: presets, overrides, user servers first, disabled and invalid entries dropped', () => {
  const ids = L.serverConfigs().map((c) => c.id);
  assert.deepEqual(ids, Object.keys(L.PRESETS));
  for (const c of L.serverConfigs()) { assert.ok(c.command && Array.isArray(c.args) && c.languages.length && c.rootPatterns.length, c.id); }
  const list = L.serverConfigs({ mine: { command: 'my-ls', languages: ['plaintext'] }, python: { args: ['--stdio', '-v'], settings: { python: { x: 1 } } }, go: { enabled: false }, bogus: { languages: ['x'] } });
  assert.equal(list[0].id, 'mine'); assert.deepEqual(list[0].args, []); assert.deepEqual(list[0].rootPatterns, ['.git']);
  const py = list.find((c) => c.id === 'python'); assert.equal(py.command, 'pyright-langserver'); assert.deepEqual(py.args, ['--stdio', '-v']); assert.deepEqual(py.settings, { python: { x: 1 } });
  assert.ok(!list.some((c) => c.id === 'go' || c.id === 'bogus'));
  assert.equal(L.serverConfigs(null).length, ids.length);
  assert.equal(L.CLIENT_CAPABILITIES.textDocument.completion.completionItem.snippetSupport, true);
});

test('which: PATH lookup with PATHEXT on Windows, extra GUI dirs on POSIX, explicit paths', () => {
  const files = new Set(['C:\\bin\\tsls.CMD', '/usr/local/bin/gopls', '/home/u/.cargo/bin/rust-analyzer', '/opt/x/clangd', 'C:\\tools\\jdtls.BAT']);
  const exists = (p) => files.has(p);
  assert.equal(which('tsls', { platform: 'win32', env: { Path: 'C:\\nope;C:\\bin', PATHEXT: '.EXE;.CMD' }, exists }), 'C:\\bin\\tsls.CMD');
  assert.equal(which('tsls', { platform: 'win32', env: {}, exists: (p) => p === 'C:\\bin\\tsls.CMD' }), null);
  assert.equal(which('C:\\tools\\jdtls', { platform: 'win32', env: {}, exists }), 'C:\\tools\\jdtls.BAT');
  assert.equal(which('C:\\tools\\jdtls.BAT', { platform: 'win32', env: {}, exists }), 'C:\\tools\\jdtls.BAT');
  assert.equal(which('gopls', { platform: 'darwin', env: { PATH: '/usr/bin', HOME: '/home/u' }, exists }), '/usr/local/bin/gopls');
  assert.equal(which('rust-analyzer', { platform: 'linux', env: { HOME: '/home/u' }, exists }), '/home/u/.cargo/bin/rust-analyzer');
  assert.equal(which('/opt/x/clangd', { platform: 'linux', env: {}, exists }), '/opt/x/clangd');
  assert.equal(which('/opt/x/none', { platform: 'linux', env: {}, exists }), null);
  assert.equal(which('nothing-here-xyz', { platform: 'linux', env: { PATH: '/usr/bin' } }), null);
  assert.equal(which('python3.12', { platform: 'win32', env: { PATH: 'C:\\py', PATHEXT: '.EXE' }, exists: (p) => p === 'C:\\py\\python3.12.EXE' }), 'C:\\py\\python3.12.EXE');
  assert.equal(which('relative\\x', { platform: 'win32', env: {}, exists: () => true }), null);
  assert.equal(which('node', { platform: process.platform, env: process.env }) !== null, true);
});

test('spawnSpec: npm .cmd shims run their node script directly; cmd.exe fallback refuses unsafe arguments', () => {
  const shim = '@ECHO off\r\nSET dp0=%~dp0\r\n"%_prog%"  "%dp0%\\node_modules\\typescript-language-server\\lib\\cli.mjs" %*\r\n';
  const W = path.win32; const file = 'C:\\npm\\tsls.cmd'; const script = W.join('C:\\npm', 'node_modules\\typescript-language-server\\lib\\cli.mjs');
  const files = new Set([script, 'C:\\npm\\node.exe']);
  assert.deepEqual(spawnSpec(file, ['--stdio'], 'win32', { read: () => shim, exists: (p) => files.has(p) }), { command: 'C:\\npm\\node.exe', args: [script, '--stdio'], shell: false });
  files.delete('C:\\npm\\node.exe');
  assert.deepEqual(spawnSpec(file, ['a%b'], 'win32', { read: () => shim, exists: (p) => files.has(p), node: () => 'C:\\node\\node.exe' }).command, 'C:\\node\\node.exe');
  const fallback = { read: () => { throw new Error('unreadable'); }, exists: () => false, node: () => null };
  assert.deepEqual(spawnSpec('C:\\Program Files\\x\\ls.cmd', ['--stdio', 'a b', 'c(d)'], 'win32', fallback), { command: '"C:\\Program Files\\x\\ls.cmd"', args: ['--stdio', '"a b"', '"c(d)"'], shell: true });
  for (const bad of ['%PATH%', 'x"y', 'a\nb']) assert.throws(() => spawnSpec('C:\\x\\ls.bat', [bad], 'win32', fallback), /cannot be passed safely/);
  assert.deepEqual(spawnSpec('C:\\x\\ls.cmd', [], 'win32', { read: () => 'no script here', exists: () => true, node: () => 'n' }), { command: 'C:\\x\\ls.cmd', args: [], shell: true });
  assert.deepEqual(spawnSpec('C:\\bin\\clangd.exe', ['--x'], 'win32'), { command: 'C:\\bin\\clangd.exe', args: ['--x'], shell: false });
  assert.deepEqual(spawnSpec('/usr/bin/gopls', [], 'linux'), { command: '/usr/bin/gopls', args: [], shell: false });
});

test('findRoot: nearest pattern, never above the open folder, folder or file dir as fallback', () => {
  const P = path.posix; const has = new Set(['/w/proj/package.json', '/w/.git', '/home/u/package.json']);
  const exists = (p) => has.has(p);
  assert.equal(findRoot('/w/proj/src/a.ts', ['package.json', '.git'], '/w', { exists, P }), '/w/proj');
  assert.equal(findRoot('/w/other/a.ts', ['package.json'], '/w', { exists, P }), '/w');
  assert.equal(findRoot('/home/u/w/a.ts', ['package.json'], '/home/u/w', { exists, P }), '/home/u/w', 'does not climb above the folder');
  assert.equal(findRoot('/elsewhere/x/a.ts', ['package.json'], '/w', { exists, P }), '/elsewhere/x');
  assert.equal(findRoot('/home/u/q/a.ts', ['package.json'], null, { exists, P }), '/home/u');
  const W = path.win32; const wh = new Set(['C:\\p\\pom.xml']);
  assert.equal(findRoot('C:\\p\\src\\A.java', ['pom.xml'], 'D:\\x', { exists: (p) => wh.has(p), P: W }), 'C:\\p');
  assert.equal(findRoot('C:\\q\\A.java', ['pom.xml'], 'C:\\q', { exists: (p) => wh.has(p), P: W }), 'C:\\q');
});

test('TypeScript lookups: global tsserver next to the server, workspace tsserver walking up', () => {
  const P = path; const js = P.join('/g', 'lib', 'node_modules', 'typescript', 'lib', 'tsserver.js');
  assert.equal(globalTsserver(P.join('/g', 'bin', 'typescript-language-server'), (p) => p === js), js);
  assert.equal(globalTsserver('/g/bin/x', () => false), null);
  const ws = P.join('/w', 'node_modules', 'typescript', 'lib', 'tsserver.js');
  assert.equal(workspaceTsserver(P.join('/w', 'pkg'), (p) => p === ws), ws);
  assert.equal(workspaceTsserver(P.join('/w', 'pkg'), () => false), null);
});

test('pathKey, realPath (symlinks and not-yet-existing files)', () => {
  assert.equal(pathKey({ Path: 'x' }), 'Path'); assert.equal(pathKey({ PATH: 'x' }), 'PATH'); assert.equal(pathKey({}), 'PATH');
  const d = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'tm-rp-'))); fs.mkdirSync(path.join(d, 'real'));
  fs.symlinkSync(path.join(d, 'real'), path.join(d, 'ln'));
  assert.equal(realPath(path.join(d, 'ln')), path.join(d, 'real'));
  assert.equal(realPath(path.join(d, 'ln', 'new', 'f.txt')), path.join(d, 'real', 'new', 'f.txt'));
  fs.rmSync(d, { recursive: true, force: true });
});

test('which: execute bit on POSIX', { skip: process.platform === 'win32' }, () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-which-')); const f = path.join(d, 'srv');
  fs.writeFileSync(f, '#!/bin/sh\n'); fs.chmodSync(f, 0o644);
  assert.equal(which('srv', { env: { PATH: d, HOME: '/nonexistent' } }), null, 'not executable');
  fs.chmodSync(f, 0o755); assert.equal(which('srv', { env: { PATH: d, HOME: '/nonexistent' } }), f);
  assert.equal(which('srv', { env: { PATH: 'relative/dir:' + path.relative(process.cwd(), d), HOME: '/nonexistent' } }), null, 'relative PATH entries are ignored');
  assert.equal(which('./srv', { env: {} }), null, 'relative command paths are resolved by the caller');
  fs.rmSync(d, { recursive: true, force: true });
});
