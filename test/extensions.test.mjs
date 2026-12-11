// Unit tests: extension manifests, semver ranges, activation matching, ZIP reader, contribution merging, host API.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import zlib from 'node:zlib';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { fork } from 'node:child_process';
import { createRequire } from 'node:module';
import * as M from '../src/core/extManifest.mjs';
import { readZip, safeEntryPath, ZipError } from '../src/core/zip.mjs';
import { createHost } from '../src/main/extHost.mjs';

const HOST = fileURLToPath(new URL('../src/main/extHost.mjs', import.meta.url));

/** Build a ZIP in memory. entries: [{ name, data, method = 8, symlink, encrypted, crc }] */
export function makeZip(entries, { zip64 = false } = {}) {
  const locals = []; const cens = []; let off = 0;
  for (const e of entries) {
    const name = Buffer.from(e.name, 'utf8'); const data = Buffer.from(e.data ?? '');
    const method = e.method ?? 8; const comp = method === 8 ? zlib.deflateRawSync(data) : data;
    const crc = e.crc ?? zlib.crc32(data);
    const lh = Buffer.alloc(30); lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(0x800 | (e.encrypted ? 1 : 0), 6); lh.writeUInt16LE(method, 8);
    lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(comp.length, 18); lh.writeUInt32LE(e.size ?? data.length, 22); lh.writeUInt16LE(name.length, 26);
    const ch = Buffer.alloc(46); ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE((3 << 8) | 20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(0x800 | (e.encrypted ? 1 : 0), 8); ch.writeUInt16LE(method, 10);
    ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(comp.length, 20); ch.writeUInt32LE(e.size ?? data.length, 24); ch.writeUInt16LE(name.length, 28);
    ch.writeUInt32LE(((e.symlink ? 0o120777 : 0o100644) << 16) >>> 0, 38); ch.writeUInt32LE(off, 42);
    locals.push(lh, name, comp); cens.push(ch, name); off += 30 + name.length + comp.length;
  }
  const cd = Buffer.concat(cens); const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(entries.length, 8); end.writeUInt16LE(zip64 ? 0xffff : entries.length, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(off, 16);
  return Buffer.concat([...locals, cd, end]);
}

const base = (extra = {}) => ({ name: 'demo', publisher: 'acme', version: '1.2.3', engines: { textmason: '^0.1.0' }, ...extra });

test('semver: parse, compare, pre-release ordering', () => {
  assert.deepEqual(M.parseSemver('v1.2.3-beta.1+build'), { major: 1, minor: 2, patch: 3, pre: ['beta', '1'] });
  assert.equal(M.parseSemver('1.2'), null); assert.equal(M.parseSemver(undefined), null);
  assert.equal(M.compareSemver('1.2.3', '1.2.4'), -1); assert.equal(M.compareSemver('2.0.0', '1.9.9'), 1); assert.equal(M.compareSemver('1.0.0', '1.0.0'), 0);
  assert.equal(M.compareSemver('1.0.0-alpha', '1.0.0'), -1); assert.equal(M.compareSemver('1.0.0', '1.0.0-rc.1'), 1);
  assert.equal(M.compareSemver('1.0.0-alpha', '1.0.0-alpha.1'), -1); assert.equal(M.compareSemver('1.0.0-alpha.1', '1.0.0-alpha'), 1);
  assert.equal(M.compareSemver('1.0.0-2', '1.0.0-10'), -1); assert.equal(M.compareSemver('1.0.0-1', '1.0.0-a'), -1); assert.equal(M.compareSemver('1.0.0-b', '1.0.0-1'), 1);
  assert.equal(M.compareSemver('1.0.0-b', '1.0.0-a'), 1); assert.equal(M.compareSemver('1.0.0-a.1', '1.0.0-a.1'), 0);
  assert.throws(() => M.compareSemver('x', '1.0.0'), /invalid version: x/); assert.throws(() => M.compareSemver('1.0.0', 'y'), /invalid version: y/);
});

test('semver ranges: caret, tilde, x-ranges, comparators, unions', () => {
  const yes = [['0.1.0', '^0.1.0'], ['0.1.9', '^0.1'], ['1.9.0', '^1.2.3'], ['0.0.3', '^0.0.3'], ['0.5.0', '^0'], ['1.2.9', '~1.2.3'], ['1.9.0', '~1'], ['1.2.7', '1.2.x'], ['1.7.0', '1.x'],
    ['5.0.0', '*'], ['5.0.0', 'x'], ['5.0.0', ''.padEnd(1, '*')], ['1.4.0', '>=1.2 <2'], ['1.0.0', '>= 1.0.0'], ['2.0.0', '1.x || 2.x'], ['1.2.3', '=1.2.3'], ['1.2.3', '1.2.3'], ['1.2.3', '<=1.2.3'],
    ['1.3.0', '>1.2'], ['1.2.4', '>1.2.3'], ['1.2.9', '<=1.2'], ['0.9.0', '<1'], ['1.0.0', '>=1.0.0-beta'], ['3.0.0', '>=1 || <0']];
  for (const [v, r] of yes) assert.equal(M.satisfies(v, r), true, `${v} ${r}`);
  const no = [['0.2.0', '^0.1.0'], ['0.0.4', '^0.0.3'], ['2.0.0', '^1.2.3'], ['1.3.0', '~1.2.3'], ['1.0.0-beta', '^1.0.0'], ['1.3.0', '1.2.x'], ['1.2.4', '1.2.3'], ['1.3.0', '<=1.2'], ['1.2.0', '>1.2'], ['1.0.0', '<1'], ['1.0.0', '<x'], ['1.0.0', 'garbage'], ['nope', '*']];
  for (const [v, r] of no) assert.equal(M.satisfies(v, r), false, `${v} ${r}`);
  assert.equal(M.parseRange(''), null); assert.equal(M.parseRange(5), null); assert.deepEqual(M.parseRange('1.x ||'), [[['>=', { major: 1, minor: 0, patch: 0, pre: [] }], ['<', { major: 2, minor: 0, patch: 0, pre: [] }]], []]);
});

test('activation events and workspace globs', () => {
  for (const e of ['onStartup', 'onCommand:a.b', 'onLanguage:toml', 'onLanguage:c++', 'workspaceContains:**/*.toml']) assert.ok(M.isActivationEvent(e), e);
  for (const e of ['*', 'onCommand:', 'onFoo', 7]) assert.ok(!M.isActivationEvent(e), String(e));
  assert.ok(M.activatesOn(['onCommand:x.y'], 'onCommand:x.y')); assert.ok(!M.activatesOn(undefined, 'onStartup'));
  assert.deepEqual(M.workspaceGlobs(['onStartup', 'workspaceContains:Cargo.toml', 'workspaceContains:**/*.rs']), ['Cargo.toml', '**/*.rs']); assert.deepEqual(M.workspaceGlobs(), []);
  const g = (glob, p, o) => M.globToRegExp(glob, o).test(p);
  assert.ok(g('**/*.toml', 'a/b/c.toml')); assert.ok(g('**/*.toml', 'c.toml')); assert.ok(!g('*.toml', 'a/c.toml'));
  assert.ok(g('src/**', 'src/x/y.js')); assert.ok(g('*.{js,ts}', 'x.ts')); assert.ok(g('a?.txt', 'ab.txt')); assert.ok(!g('a?.txt', 'a/.txt'));
  assert.ok(g('file(1).txt', 'file(1).txt')); assert.ok(g('a,b}', 'a,b}')); assert.ok(!g('Cargo.toml', 'cargo.toml')); assert.ok(g('Cargo.toml', 'cargo.toml', { nocase: true }));
  assert.equal(M.matchWorkspace(['**/*.rs', 'Cargo.toml'], ['README.md', 'src/main.rs']), 'src/main.rs');
  assert.equal(M.matchWorkspace(['*.zig'], ['README.md']), null);
});

test('manifest validation: valid manifest is normalised, implied onCommand events added', () => {
  const r = M.validateManifest(base({ displayName: 'Demo', description: 'd', main: 'ext.js', activationEvents: ['onLanguage:toml'], permissions: ['network', 'network', 'clipboard'],
    contributes: {
      commands: [{ id: 'demo.run', title: 'Run', category: 'Demo' }, { id: 'demo.other', title: 'Other' }],
      menus: { 'editor/context': [{ command: 'demo.run' }], commandPalette: [{ command: 'demo.other', hidden: true }], 'view/title': [] },
      keybindings: [{ command: 'demo.run', key: 'Ctrl+K X', mac: 'Cmd+K X' }],
      languages: [{ id: 'toml', extensions: ['.toml'], aliases: ['TOML', 3], configuration: 'lang.json' }], grammars: [{ language: 'toml', format: 'udl', path: 'g.json' }],
      snippets: [{ language: 'toml', path: 's.json' }], themes: [{ id: 'dusk', path: 't.json' }],
      settings: [{ key: 'demo.size', type: 'number', default: 3, description: 'Size' }, { key: 'demo.flag', type: 'boolean' }],
    } }), { appVersion: '0.1.0' });
  assert.deepEqual(r.errors, []); assert.deepEqual(r.warnings, ['menu location view/title is not supported']);
  const m = r.manifest;
  assert.equal(m.id, 'acme.demo'); assert.equal(m.displayName, 'Demo'); assert.deepEqual(m.permissions, ['network', 'clipboard']);
  assert.deepEqual(m.activationEvents, ['onLanguage:toml', 'onCommand:demo.run', 'onCommand:demo.other']);
  assert.deepEqual(m.contributes.menus, { 'editor/context': [{ command: 'demo.run', group: 'extensions', hidden: false }], commandPalette: [{ command: 'demo.other', group: 'extensions', hidden: true }] });
  assert.equal(m.contributes.commands[1].category, ''); assert.deepEqual(m.contributes.languages[0].aliases, ['TOML']); assert.equal(m.contributes.themes[0].label, 'dusk');
  assert.equal(m.contributes.keybindings[0].mac, 'Cmd+K X'); assert.equal(m.contributes.settings[1].description, '');
  const plain = M.validateManifest(base(), {}).manifest;
  assert.equal(plain.displayName, 'demo'); assert.equal(plain.main, null); assert.deepEqual(plain.contributes.commands, []);
});

test('manifest validation: errors and warnings', () => {
  assert.deepEqual(M.validateManifest(null).errors, ['package.json must contain a JSON object']); assert.ok(M.validateManifest([]).errors.length);
  const bad = M.validateManifest({ name: 'Bad Name', publisher: '', version: '1', displayName: 3, description: 4, main: '../x.js', engines: { textmason: '!!' }, activationEvents: ['*'], permissions: ['root'] }).errors;
  for (const frag of ['name must', 'publisher must', 'version must', 'displayName', 'description', 'main must', 'engines.textmason', 'unknown activation event: *', 'unknown permission: root']) assert.ok(bad.some((e) => e.includes(frag)), frag);
  assert.match(M.validateManifest(base({ engines: { textmason: '^2.0.0' } }), { appVersion: '0.1.0' }).errors[0], /requires TextMason \^2\.0\.0 \(this is 0\.1\.0\)/);
  assert.match(M.validateManifest(base({ main: '/abs.js' })).errors[0], /main/);
  assert.match(M.validateManifest(base({ activationEvents: 'onStartup', permissions: 'x' })).errors.join(), /activationEvents must be an array.*permissions must be an array/);
  assert.match(M.validateManifest(base({ contributes: [] })).errors.join(), /contributes must be an object/);
  const c = (contributes) => M.validateManifest(base({ contributes })).errors.join(' | ');
  assert.match(c({ commands: {} }), /contributes.commands must be an array/);
  assert.match(c({ commands: [{ id: 'nodot', title: 'x' }] }), /commands\[0\].id/);
  assert.match(c({ commands: [{ id: 'a.b' }] }), /commands\[0\].title/);
  assert.match(c({ menus: [] }), /menus must be an object/);
  assert.match(c({ menus: { 'editor/context': {} } }), /menus.editor\/context must be an array/);
  assert.match(c({ menus: { 'editor/context': [{ command: 'a.b' }] } }), /undeclared command a.b/);
  assert.match(c({ keybindings: [{ command: 'a.b', key: 'Ctrl+1' }] }), /keybindings\[0\]/);
  assert.match(c({ languages: [{ id: 'bad id' }] }), /languages\[0\].id/);
  assert.match(c({ languages: [{ id: 'x', extensions: ['x'] }] }), /extensions must look like/);
  assert.match(c({ languages: [{ id: 'x', configuration: '../c.json' }] }), /configuration must be a relative path/);
  assert.match(c({ grammars: [{ language: 'x', format: 'tmLanguage', path: 'g' }] }), /grammars\[0\]/);
  assert.match(c({ snippets: [{ language: 'x' }] }), /snippets\[0\]/);
  assert.match(c({ themes: [{ id: 'a b', path: 't' }] }), /themes\[0\]/);
  assert.match(c({ settings: [{ key: 'nodot', type: 'string' }] }), /settings\[0\].key/);
  assert.match(c({ settings: [{ key: 'a.b', type: 'date' }] }), /settings\[0\].type/);
  assert.match(c({ settings: [{ key: 'a.b', type: 'array', default: {} }] }), /default must be a array/);
  assert.match(c({ settings: [{ key: 'a.b', type: 'object', default: null }] }), /default must be a object/);
  assert.deepEqual(M.validateManifest(base({ main: 'x.js' })).warnings, ['main is set but no activation event will ever run it']);
  const noMain = M.validateManifest(base({ activationEvents: ['onStartup'] }));
  assert.deepEqual(noMain.warnings, ['activationEvents are ignored without main']); assert.deepEqual(noMain.manifest.activationEvents, []);
});

test('mergeContributions: first extension wins, conflicts reported, languages merged', () => {
  const mk = (id, contributes) => ({ manifest: M.validateManifest({ ...base(), name: id, contributes }).manifest });
  const a = mk('a', { commands: [{ id: 'x.run', title: 'Run' }, { id: 'file.save', title: 'Clash' }], menus: { 'editor/context': [{ command: 'x.run' }, { command: 'file.save' }] }, keybindings: [{ command: 'x.run', key: 'Ctrl+K Q' }],
    languages: [{ id: 'toml', extensions: ['.toml'], aliases: ['TOML'] }], grammars: [{ language: 'toml', format: 'monarch', path: 'g.json' }], snippets: [{ language: 'toml', path: 's.json' }], themes: [{ id: 'dusk', path: 't.json' }], settings: [{ key: 'x.size', type: 'number', default: 1 }] });
  const b = mk('b', { commands: [{ id: 'x.run', title: 'Again' }, { id: 'y.go', title: 'Go' }], keybindings: [{ command: 'y.go', key: 'ctrl+k q' }],
    languages: [{ id: 'toml', extensions: ['.tml', '.toml'], aliases: ['Toml'], filenames: ['Cargo.lock'], configuration: 'c.json' }, { id: 'ini2' }], grammars: [{ language: 'toml', format: 'udl', path: 'u.json' }], themes: [{ id: 'dusk', path: 'x.json' }], settings: [{ key: 'x.size', type: 'number' }] });
  const m = M.mergeContributions([a, b], { builtinCommands: ['file.save'] });
  assert.deepEqual(m.commands.map((c) => `${c.id}@${c.extension}`), ['x.run@acme.a', 'y.go@acme.b']);
  assert.deepEqual(m.menus['editor/context'].map((x) => x.command), ['x.run']);
  assert.deepEqual(m.keybindings.map((k) => k.command), ['x.run']);
  const toml = m.languages.find((l) => l.id === 'toml');
  assert.deepEqual(toml.extensions, ['.toml', '.tml']); assert.deepEqual(toml.aliases, ['TOML', 'Toml']); assert.deepEqual(toml.filenames, ['Cargo.lock']); assert.deepEqual(toml.configuration, { extension: 'acme.b', path: 'c.json' });
  assert.equal(m.languages.find((l) => l.id === 'ini2').configuration, undefined);
  assert.equal(m.grammars.length, 1); assert.equal(m.themes.length, 1); assert.equal(m.settings.length, 1); assert.equal(m.snippets.length, 1);
  assert.equal(m.conflicts.length, 6, m.conflicts.join('\n'));
  assert.ok(m.conflicts.some((c) => c.includes('"file.save" is already provided by TextMason')));
  assert.ok(m.conflicts.some((c) => c.includes('grammar for "toml"')));
  assert.equal(M.mergeContributions([b]).languages.find((l) => l.id === 'toml').configuration.path, 'c.json');
});

test('zip reader: stored and deflated entries, directories, top-level checks', () => {
  const z = makeZip([{ name: 'pkg/', data: '' }, { name: 'pkg/package.json', data: '{"a":1}', method: 0 }, { name: 'pkg/src\\main.js', data: 'x'.repeat(5000) }, { name: 'empty.txt', data: '' }]);
  const e = readZip(z);
  assert.deepEqual(e.map((x) => [x.path, x.dir]), [['pkg', true], ['pkg/package.json', false], ['pkg/src/main.js', false], ['empty.txt', false]]);
  assert.equal(e[1].data.toString(), '{"a":1}'); assert.equal(e[2].data.length, 5000);
  const latin = makeZip([{ name: 'a.txt', data: 'x' }]); latin.writeUInt16LE(0, latin.length - 22 - 46 - 5 + 8); // clear the UTF-8 flag in the central header
  assert.equal(readZip(latin)[0].path, 'a.txt');
});

test('zip reader: rejects traversal, absolute paths, symlinks, bombs and corrupt archives', () => {
  const bad = (entries, re, opts, zopts) => assert.throws(() => readZip(makeZip(entries, zopts), opts), (e) => e instanceof ZipError && re.test(e.message), String(re));
  bad([{ name: '../evil.txt', data: 'x' }], /path traversal/);
  bad([{ name: 'a/../../evil.txt', data: 'x' }], /path traversal/);
  bad([{ name: '..\\evil.txt', data: 'x' }], /path traversal/);
  bad([{ name: '/etc/passwd', data: 'x' }], /absolute path/);
  bad([{ name: 'C:/Windows/x.dll', data: 'x' }], /absolute path/);
  bad([{ name: '\\\\server\\share\\x', data: 'x' }], /absolute path/);
  bad([{ name: 'link', data: '/etc/passwd', symlink: true }], /symbolic link/);
  bad([{ name: 'a.txt', data: 'x', encrypted: true }], /encrypted/);
  bad([{ name: 'A.txt', data: 'x' }, { name: 'a.txt', data: 'y' }], /duplicate entry/);
  bad([{ name: 'a.txt', data: 'x', method: 12 }], /unsupported compression method 12/);
  bad([{ name: 'a.txt', data: 'hello', crc: 1 }], /checksum mismatch/);
  bad([{ name: 'big.bin', data: Buffer.alloc(2048) }], /expands to more than/, { maxBytes: 1024 });
  bad([{ name: 'liar.bin', data: Buffer.alloc(4096), size: 10 }], /cannot inflate/); // declared size smaller than real output (zip bomb)
  bad([{ name: 'a.txt', data: 'x' }], /ZIP64/, {}, { zip64: true });
  bad([{ name: './', data: '' }], /invalid entry name/);
  bad([{ name: 'file.txt:secret', data: 'x' }], /character not allowed/); // NTFS alternate data stream
  for (const n of ['CON', 'aux.txt', 'sub/Nul', 'com1.js', 'LPT9.md', 'prn .txt']) bad([{ name: n, data: 'x' }], /reserved device name/);
  for (const n of ['trail.', 'trail ', 'dir./x']) bad([{ name: n, data: 'x' }], /may not end with a dot or space/);
  for (const n of ['a<b', 'a>b', 'a"b', 'a|b', 'a?b', 'a*b']) bad([{ name: n, data: 'x' }], /character not allowed/);
  bad([{ name: 'a\x01b', data: 'x' }], /invalid entry name/);
  bad([{ name: 'café.txt', data: 'x' }, { name: 'café.txt', data: 'y' }], /duplicate entry/); // NFC vs NFD
  bad([{ name: 'a', data: 'x' }, { name: 'a/b', data: 'y' }], /"a" is both a file and a folder/);
  bad([{ name: 'a/b', data: 'y' }, { name: 'A', data: 'x' }], /is both a file and a folder/);
  bad([{ name: 'd/', data: '' }, { name: 'd/', data: '' }], /duplicate entry/);
  bad([{ name: 'f', data: 'x' }, { name: 'f/', data: '' }], /duplicate entry/);
  assert.deepEqual(readZip(makeZip([{ name: 'conx.txt', data: 'x' }, { name: 'd/', data: '' }, { name: 'd/e.txt', data: 'y' }, { name: 'com10', data: 'z' }])).map((e) => e.path), ['conx.txt', 'd', 'd/e.txt', 'com10']);
  assert.throws(() => readZip(Buffer.alloc(30)), /no end of central directory/);
  assert.throws(() => readZip(Buffer.alloc(5)), /too small/);
  assert.throws(() => readZip('nope'), /expected a Buffer/);
  assert.throws(() => readZip(Buffer.alloc(2000), { maxBytes: 1000 }), /larger than/);
  const z = makeZip([{ name: 'a.txt', data: 'hello' }]);
  const cdOff = z.readUInt32LE(z.length - 6);
  const broken = Buffer.from(z); broken.writeUInt32LE(0, cdOff); assert.throws(() => readZip(broken), /corrupt central directory/);
  const badLocal = Buffer.from(z); badLocal.writeUInt32LE(0, 0); assert.throws(() => readZip(badLocal), /corrupt local header/);
  const truncated = Buffer.from(z); truncated.writeUInt32LE(9999, cdOff + 20); assert.throws(() => readZip(truncated), /truncated entry/);
  assert.throws(() => safeEntryPath('a\0b'), /invalid entry name/); assert.throws(() => safeEntryPath(''), /invalid entry name/);
});

// ---- extension host API (in-process; the real utilityProcess path is covered by the integration tests)
function hostHarness(exts, { answer = () => null, activateTimeout } = {}) {
  const sent = []; let seq = 1000;
  const host = createHost({ activateTimeout, send: (m) => {
    sent.push(m);
    if (m.t === 'req') queueMicrotask(() => { let result, error; try { result = answer(m); } catch (e) { error = e.message; } host.onMessage({ t: 'res', id: m.id, result, error }); });
  } });
  const call = async (msg) => { const id = ++seq; await host.onMessage({ ...msg, id }); return sent.find((x) => x.t === 'res' && x.id === id); };
  return { host, sent, call, init: () => call({ t: 'init', extensions: exts, rootPath: '/ws', config: { 'demo.size': 2 } }) };
}
function writeExt(dir, files) { for (const [f, s] of Object.entries(files)) { const p = path.join(dir, f); fs.mkdirSync(path.dirname(p), { recursive: true }); fs.writeFileSync(p, s); } return dir; }

test('extension host: activation, commands, documents, providers, UI requests, permissions', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-exthost-'));
  const dir = writeExt(path.join(root, 'demo'), { 'main.mjs': `
    export let seen = [];
    export async function activate(api) {
      api.commands.registerCommand('demo.echo', (...a) => a);
      api.commands.registerCommand('demo.fail', () => { throw new Error('boom'); });
      api.commands.registerCommand('demo.ui', async () => [await api.window.showInformationMessage('hi', 'A', 'B'), await api.window.showWarningMessage('w'), await api.window.showErrorMessage('e'),
        await api.window.showQuickPick(['x', { label: 'y', description: 'd' }], { placeHolder: 'pick' }), await api.window.showQuickPick(Promise.resolve(['z'])), await api.window.showInputBox({ prompt: 'p' }), await api.commands.executeCommand('text.upper', 1), await api.commands.executeCommand('demo.echo', 2), await api.commands.executeCommand('tools.run1').catch((e) => e.message)]);
      api.commands.registerCommand('demo.ed', async () => { const d = api.editor.activeDocument; return [d.getText(), d.getText({ startLineNumber: 1, startColumn: 2, endLineNumber: 1, endColumn: 4 }), d.getText({ startLineNumber: 1, startColumn: 3, endLineNumber: 2, endColumn: 2 }), d.lineCount, api.editor.selections, await api.editor.edit([{ range: { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }, text: '>' }]), await api.editor.insertSnippet('$0x'), api.workspace.textDocuments.length, api.workspace.rootPath, (await api.workspace.openTextDocument('/ws/a.txt')).getText()]; });
      api.commands.registerCommand('demo.perm', async (what) => { if (what === 'read') return api.workspace.fs.readFile('b.txt'); if (what === 'write') return api.workspace.fs.writeFile('b.txt', 'x'); if (what === 'open') return api.workspace.openTextDocument('/ws/other.txt'); if (what === 'clipR') return api.env.clipboard.readText(); return api.env.clipboard.writeText('c'); });
      api.commands.registerCommand('demo.cfg', () => [api.workspace.getConfiguration('demo').get('size'), api.workspace.getConfiguration('demo').get('none', 7), api.workspace.getConfiguration().has('demo.size'), api.extension.id]);
      const out = api.window.createOutputChannel('Demo'); out.append('a'); out.appendLine('b'); out.clear(); out.show();
      const item = api.window.createStatusBarItem('left', 5); item.text = 'hidden'; item.show(); item.text = 'shown'; item.tooltip = null; item.hide(); item.command = 'demo.echo';
      api.window.createStatusBarItem().show();
      api.languages.registerCompletionItemProvider('plaintext', { provideCompletionItems: (doc, pos) => [doc.getText().slice(0, 3), { label: 'obj', insertText: 'o$0', snippet: true, kind: 'snippet' }] }, '.');
      api.languages.registerCompletionItemProvider([{ language: 'markdown' }], { provideCompletionItems: () => ({ items: [{ label: 'md' }] }) });
      api.languages.registerHoverProvider('plaintext', { provideHover: (doc, pos) => (pos.lineNumber === 1 ? { contents: 'hover ' + pos.column } : pos.lineNumber === 2 ? { contents: ['a', 'b'] } : null) });
      const fmt = api.languages.registerDocumentFormattingEditProvider('plaintext', { provideDocumentFormattingEdits: () => [{ range: { startLineNumber: 1 }, newText: 'N' }, { range: {}, text: 'T' }, { range: {} }] });
      api.languages.registerDocumentFormattingEditProvider('json', { provideDocumentFormattingEdits: () => null });
      api.languages.registerHoverProvider('json', { provideHover: () => { throw new Error('hover broke'); } });
      api.workspace.onDidOpenTextDocument((d) => seen.push('open:' + d.languageId));
      api.workspace.onDidChangeTextDocument((d) => seen.push('change:' + d.version));
      api.workspace.onDidSaveTextDocument((d) => seen.push('save:' + d.uri));
      const sub = api.workspace.onDidCloseTextDocument(() => seen.push('close'));
      api.workspace.onDidCloseTextDocument(() => { throw new Error('listener broke'); });
      api.editor.onDidChangeActiveDocument((d) => seen.push('active:' + (d ? d.uri : 'none')));
      api.commands.registerCommand('demo.unsub', () => { sub.dispose(); sub.dispose(); fmt.dispose(); return seen; });
      return 'ignored';
    }
    export function deactivate() { seen.push('deactivated'); }` });
  const { host, sent, call, init } = hostHarness([{ id: 'acme.demo', dir, main: 'main.mjs', permissions: ['workspace.read'], activationEvents: ['onStartup', 'onCommand:demo.echo'] }], {
    answer: (m) => ({ 'message.show': () => m.params.items[0] ?? null, quickPick: () => (m.params.placeholder === 'pick' ? 1 : null), inputBox: () => null, 'command.execute': () => 'ran ' + m.params.command, 'editor.edit': () => true, 'editor.insertSnippet': () => true, 'fs.read': () => ({ path: '/ws/a.txt', text: 'disk' }) }[m.method]()),
  });
  assert.equal((await init()).result, true);
  assert.deepEqual((await call({ t: 'activate', event: 'onLanguage:none' })).result, []);
  assert.deepEqual((await call({ t: 'activate', event: 'onStartup' })).result, ['acme.demo']);
  assert.deepEqual((await call({ t: 'activate', event: 'onCommand:demo.echo' })).result, ['acme.demo']); // already active: no second activation
  assert.equal(sent.filter((m) => m.t === 'state' && m.state === 'active').length, 1);
  const ex = (command, args = []) => call({ t: 'call', method: 'executeCommand', params: { command, args } });
  assert.deepEqual((await ex('demo.echo', [1, 'two'])).result, [1, 'two']);
  assert.match((await ex('demo.fail')).error, /demo.fail: boom/);
  assert.match((await ex('nope')).error, /command not found/);
  const ui = await ex('demo.ui'); assert.deepEqual(ui.result, ui.error || ['A', null, null, { label: 'y', description: 'd' }, undefined, undefined, 'ran text.upper', [2], 'acme.demo: executeCommand may run only the extension\'s own commands and the allowed TextMason commands (see docs/EXTENSIONS.md), not tools.run1']);
  assert.deepEqual((await ex('demo.cfg')).result, [2, 7, true, 'acme.demo']);
  await host.onMessage({ t: 'event', name: 'config', data: {} }); assert.deepEqual((await ex('demo.cfg')).result, [undefined, 7, false, 'acme.demo']);

  const doc = { uri: 'file:///ws/a.txt', path: '/ws/a.txt', languageId: 'plaintext', version: 1, text: 'hello\r\nworld' };
  await host.onMessage({ t: 'event', name: 'docOpen', data: doc });
  await host.onMessage({ t: 'event', name: 'active', data: { uri: doc.uri, selections: [{ startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 3 }] } });
  await host.onMessage({ t: 'event', name: 'active', data: { uri: doc.uri, selections: [] } }); // same document: no second event
  await host.onMessage({ t: 'event', name: 'docChange', data: { uri: doc.uri, version: 2, text: 'hello\r\nworld' } });
  await host.onMessage({ t: 'event', name: 'docChange', data: { uri: 'file:///unknown', version: 2, text: '' } });
  await host.onMessage({ t: 'event', name: 'docSave', data: { uri: doc.uri } }); await host.onMessage({ t: 'event', name: 'docSave', data: { uri: 'x' } });
  await host.onMessage({ t: 'event', name: 'workspace', data: { rootPath: '/ws' } }); await host.onMessage({ t: 'event', name: 'nope' });
  const ed = (await ex('demo.ed')).result;
  assert.deepEqual(ed, ['hello\r\nworld', 'el', 'llo\r\nw', 2, [], true, true, 1, '/ws', 'hello\r\nworld']);
  const prov = sent.filter((m) => m.method === 'provider.register').map((m) => m.params);
  assert.deepEqual(prov.map((p) => [p.kind, p.languages.join()]), [['completion', 'plaintext'], ['completion', 'markdown'], ['hover', 'plaintext'], ['formatting', 'plaintext'], ['formatting', 'json'], ['hover', 'json']]);
  assert.deepEqual(prov[0].triggerCharacters, ['.']);
  const pv = (handle, extra = {}) => call({ t: 'call', method: 'provide', params: { handle, uri: doc.uri, position: { lineNumber: 1, column: 2 }, ...extra } });
  assert.deepEqual((await pv(prov[0].handle)).result, [{ label: 'hel' }, { label: 'obj', kind: 'snippet', detail: undefined, documentation: undefined, insertText: 'o$0', snippet: true, sortText: undefined }]);
  assert.deepEqual((await pv(prov[1].handle, { document: { uri: 'u', languageId: 'markdown', text: '' } })).result.map((c) => c.label), ['md']);
  assert.deepEqual((await pv(prov[2].handle)).result, { contents: ['hover 2'], range: undefined });
  assert.deepEqual((await pv(prov[2].handle, { position: { lineNumber: 2, column: 1 } })).result.contents, ['a', 'b']);
  assert.equal((await pv(prov[2].handle, { position: { lineNumber: 3, column: 1 } })).result, null);
  assert.deepEqual((await pv(prov[3].handle)).result.map((e) => e.text), ['N', 'T', '']);
  assert.deepEqual((await pv(prov[4].handle)).result, []);
  assert.equal((await pv(prov[5].handle)).result, null);
  assert.equal((await pv(999)).result, null);
  assert.ok(sent.some((m) => m.t === 'log' && /hover provider failed: hover broke/.test(m.text)));

  assert.match((await ex('demo.perm', ['write'])).error, /needs the "workspace.write" permission/);
  assert.match((await ex('demo.perm', ['clipR'])).error, /needs the "clipboard" permission/);
  assert.match((await ex('demo.perm', ['clipW'])).error, /needs the "clipboard" permission/);
  assert.equal((await ex('demo.perm', ['read'])).result, 'disk');
  assert.equal((await ex('demo.perm', ['open'])).result.text === undefined, true);
  await host.onMessage({ t: 'event', name: 'docClose', data: { uri: doc.uri } }); await host.onMessage({ t: 'event', name: 'docClose', data: { uri: doc.uri } });
  assert.ok(sent.some((m) => m.t === 'log' && /close listener failed: listener broke/.test(m.text)));
  const seen = (await ex('demo.unsub')).result;
  assert.deepEqual(seen, ['open:plaintext', 'active:file:///ws/a.txt', 'change:2', 'save:file:///ws/a.txt', 'close']);
  assert.ok(sent.some((m) => m.method === 'provider.unregister'));
  const notes = sent.filter((m) => m.t === 'notify').map((m) => m.method);
  for (const n of ['command.register', 'output.append', 'output.clear', 'output.show', 'status.update']) assert.ok(notes.includes(n), n);
  const status = sent.filter((m) => m.method === 'status.update').map((m) => [m.params.text, m.params.visible, m.params.alignment]);
  assert.deepEqual(status.slice(0, 4), [['hidden', true, 'left'], ['shown', true, 'left'], ['shown', true, 'left'], ['shown', false, 'left']]);
  assert.deepEqual((await call({ t: 'call', method: 'status' })).result, [{ id: 'acme.demo', state: 'active', error: null }]);
  assert.match((await call({ t: 'call', method: 'bogus' })).error, /unknown call bogus/);
  await call({ t: 'call', method: 'deactivate', params: { extension: 'none' } });
  await call({ t: 'call', method: 'deactivateAll' });
  for (const n of ['command.unregister', 'status.dispose']) assert.ok(sent.some((m) => m.method === n), n);
  const mod = await import(pathToFileURL(path.join(dir, 'main.mjs')).href);
  assert.equal(mod.seen.at(-1), 'deactivated');
  await host.onMessage({ t: 'res', id: 424242 }); // stale responses are ignored
});

test('extension host: failing, hanging and misbehaving extensions are isolated', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-exthost-'));
  const bad = writeExt(path.join(root, 'bad'), { 'main.cjs': 'exports.activate = () => { throw new Error("activate exploded"); };' });
  const good = writeExt(path.join(root, 'good'), { 'main.cjs': `
    exports.activate = (api) => {
      api.commands.registerCommand('good.ok', () => 'ok');
      api.commands.registerCommand('good.dup', () => 1);
      try { api.commands.registerCommand('good.dup', () => 2); } catch (e) { api.commands.registerCommand('good.dupErr', () => e.message); }
      try { api.commands.registerCommand('good.nofn'); } catch (e) { api.commands.registerCommand('good.nofnErr', () => e.message); }
      try { api.languages.registerHoverProvider([], {}); } catch (e) { api.commands.registerCommand('good.selErr', () => e.message); }
    };
    exports.deactivate = () => { throw new Error('deactivate exploded'); };` });
  const def = writeExt(path.join(root, 'def'), { 'main.mjs': 'export default { activate(api) { api.commands.registerCommand("def.x", () => "default export"); } };' });
  const none = writeExt(path.join(root, 'none'), { 'main.mjs': 'export const nothing = 1;' });
  const slow = writeExt(path.join(root, 'slow'), { 'main.mjs': 'export function activate() { return new Promise(() => {}); }' });
  const ext = (id, dir, main, events = ['onStartup']) => ({ id, dir, main, permissions: [], activationEvents: events });
  const { sent, call, init } = hostHarness([ext('a.bad', bad, 'main.cjs'), ext('a.good', good, 'main.cjs'), ext('a.def', def, 'main.mjs'), ext('a.none', none, 'main.mjs'), ext('a.slow', slow, 'main.mjs', ['onCommand:slow.x'])], { activateTimeout: 200 });
  await init();
  assert.deepEqual((await call({ t: 'activate', event: 'onStartup' })).result, ['a.bad', 'a.good', 'a.def', 'a.none']);
  const st = (await call({ t: 'call', method: 'status' })).result;
  assert.deepEqual(st.map((s) => s.state), ['failed', 'active', 'active', 'active', 'inactive']);
  assert.match(st[0].error, /activate exploded/);
  const ex = async (command) => (await call({ t: 'call', method: 'executeCommand', params: { command } })).result;
  assert.equal(await ex('good.ok'), 'ok'); assert.equal(await ex('def.x'), 'default export');
  assert.match(await ex('good.dupErr'), /already registered by a.good/); assert.match(await ex('good.nofnErr'), /needs a function/); assert.match(await ex('good.selErr'), /language selector/);
  await call({ t: 'activate', event: 'onStartup' }); // failed extensions are not retried
  await call({ t: 'call', method: 'deactivateAll' });
  assert.ok(sent.some((m) => m.t === 'log' && /deactivate failed: deactivate exploded/.test(m.text)));
  await call({ t: 'activate', event: 'onCommand:slow.x' });
  assert.match(sent.filter((m) => m.t === 'state' && m.ext === 'a.slow').at(-1).error, /did not finish within 0.2 s/);
});

test('extension host: uncaught errors are attributed to the extension whose file threw', () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-exthost-'));
  const dir = writeExt(path.join(root, 'thrower'), { 'main.cjs': 'exports.boom = () => { throw new Error("trusted boom"); };' });
  const { host, sent, init } = hostHarness([{ id: 't.ext', dir, main: 'main.cjs', permissions: [], activationEvents: [] }]);
  return init().then(() => {
    try { createRequire(path.join(dir, 'x.js'))(path.join(dir, 'main.cjs')).boom(); } catch (e) { host.onUncaught(e); }
    host.onUncaught(new Error('anonymous')); host.onUncaught('plain');
    const logs = sent.filter((m) => m.t === 'log').map((m) => [m.ext, m.text]);
    assert.ok(logs.some(([ext, text]) => ext === 't.ext' && /trusted boom/.test(text)), JSON.stringify(logs));
    assert.ok(logs.some(([ext, text]) => ext === null && /extension unknown/.test(text)));
  });
});

/** Drive a real host process (guards lock process-wide properties, so they cannot run inside the test runner). */
function forkHost(exts) {
  const cp = fork(HOST, [], { serialization: 'advanced', stdio: ['ignore', 'ignore', 'pipe', 'ipc'] });
  const waiters = new Map(); const sent = []; let seq = 0;
  cp.on('message', (m) => {
    sent.push(m);
    if (m.t === 'res') { waiters.get(m.id)?.(m); waiters.delete(m.id); }
    if (m.t === 'req') cp.send({ t: 'res', id: m.id, result: `main got ${m.method} ${m.params.command || ''}`.trim() });
  });
  const call = (msg) => new Promise((resolve) => { const id = ++seq; waiters.set(id, resolve); cp.send({ ...msg, id }); });
  return { cp, sent, call, init: () => call({ t: 'init', key: 'k1', extensions: exts }) };
}

test('extension host guards: blocked paths for an extension without permissions, allowed paths with them', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-exthost-'));
  const appFile = fileURLToPath(new URL('../src/core/jsonc.mjs', import.meta.url));
  const probe = `
    const tm = require('textmason'); const { pathToFileURL } = require('url');
    const t = async (fn) => { try { const v = await fn(); return v === undefined ? 'ALLOWED' : v; } catch (e) { return 'BLOCKED ' + e.message; } };
    exports.activate = () => tm.commands.registerCommand(tm.extension.id + '.try', async () => ({
      requireCp: await t(() => { require('child_process'); }), requireNodeHttp: await t(() => { require('node:http'); }),
      getBuiltin: await t(() => { process.getBuiltinModule('child_process'); }), getBuiltinNet: await t(() => { process.getBuiltinModule('node:net'); }),
      binding: await t(() => { process.binding('spawn_sync'); }), linked: await t(() => { process._linkedBinding('x'); }), dlopen: await t(() => { process.dlopen({ exports: {} }, '/nope.node'); }),
      dataImport: await t(async () => { await import('data:text/javascript,export default 1'); }), apiUrl: await t(async () => { await import('textmason-api:other.ext'); }),
      fs: await t(() => { require('fs'); }), fsp: await t(() => { require('fs/promises'); }), esmFs: await t(async () => { await import('node:fs'); }),
      vm: await t(() => { require('vm'); }), mod: await t(() => { require('module'); }),
      createRequire: await t(() => { module.constructor.createRequire('/tmp/x.js')('child_process'); }),
      loadNull: await t(() => { module.constructor._load('child_process', null); }),
      requireOutside: await t(() => { require(${JSON.stringify(appFile)}); }), importOutside: await t(async () => { await import(pathToFileURL(${JSON.stringify(appFile)}).href); }),
      reallyExit: await t(() => { process.reallyExit(1); }), abort: await t(() => { process.abort(); }), exit: await t(() => { process.exit(0); }),
      killSelf: await t(() => { process.kill(process.pid, 'SIGKILL'); }), killParent: await t(() => { process.kill(process.ppid, 0); }), killGroup: await t(() => { process.kill(0); }), killOther: await t(() => { process.kill(999999, 0); }),
      overwriteLoad: await t(() => { module.constructor._load = () => 1; return module.constructor._load.name; }),
      registerHooks: await t(() => { module.constructor.registerHooks({}); }),
      stackLimit: await t(() => { Error.stackTraceLimit = 0; require('child_process'); }),
      otherApi: await t(() => String(globalThis[Symbol.for('textmason.extensionApi')]('other.ext'))),
      fetch: await t(async () => { await fetch('http://127.0.0.1:1'); }),
      esmApi: await t(async () => (await import('./esm.mjs')).default), readOwn: await t(() => tm.extension.readFile('data.txt')), readEscape: await t(() => tm.extension.readFile('../other/main.cjs')),
      cmdTool: await t(() => tm.commands.executeCommand('tools.run1')), cmdAllowed: await t(() => tm.commands.executeCommand('text.upper')),
      cmdOwnDeclared: await t(() => tm.commands.executeCommand(tm.extension.id + '.declared')), cmdOther: await t(() => tm.commands.executeCommand(tm.extension.id === 'other' ? 'restricted.try' : 'other.try')),
    }));`;
  const restricted = writeExt(path.join(root, 'restricted'), { 'main.cjs': probe, 'data.txt': 'own data', 'esm.mjs': "import tm, { window } from 'textmason'; export default typeof tm.commands.registerCommand + (window ? '+window' : '');" });
  const other = writeExt(path.join(root, 'other'), { 'main.cjs': probe, 'data.txt': 'other data' });
  const h = forkHost([
    { id: 'restricted', dir: restricted, main: 'main.cjs', permissions: [], activationEvents: ['onStartup'], commands: ['restricted.try', 'restricted.declared'] },
    { id: 'other', dir: other, main: 'main.cjs', permissions: ['process.spawn', 'network', 'workspace.read'], activationEvents: ['onStartup'] },
  ]);
  try {
    await h.init(); await h.call({ t: 'activate', event: 'onStartup' });
    const r = (await h.call({ t: 'call', method: 'executeCommand', params: { command: 'restricted.try' } })).result;
    const blocked = (k, re) => assert.match(String(r[k]), re, `${k}: ${r[k]}`);
    for (const k of ['requireCp', 'getBuiltin', 'createRequire', 'loadNull', 'vm', 'mod']) blocked(k, /BLOCKED .*needs the "process.spawn" permission/);
    for (const k of ['requireNodeHttp', 'getBuiltinNet', 'fetch']) blocked(k, /BLOCKED .*needs the "network" permission/);
    for (const k of ['fs', 'fsp', 'esmFs']) blocked(k, /BLOCKED .*needs the "workspace.read" or "workspace.write" permission/);
    for (const k of ['binding', 'linked', 'dlopen', 'reallyExit', 'abort', 'registerHooks']) blocked(k, /BLOCKED .*is not available to extensions/);
    blocked('dataImport', /BLOCKED .*"data:" URLs are not allowed/); blocked('apiUrl', /BLOCKED .*"textmason-api:" URLs are not allowed/);
    blocked('requireOutside', /BLOCKED .*outside the extension folder/); blocked('importOutside', /BLOCKED .*outside the extension folder/);
    blocked('exit', /BLOCKED Extensions may not exit/);
    for (const k of ['killSelf', 'killParent', 'killGroup']) blocked(k, /BLOCKED .*may not signal the extension host or TextMason/);
    blocked('killOther', /BLOCKED .*needs the "process.spawn" permission/);
    assert.equal(r.overwriteLoad, 'guardedLoad'); blocked('stackLimit', /BLOCKED .*process.spawn/);
    assert.equal(r.otherApi, 'undefined'); assert.equal(r.esmApi, 'function+window'); assert.equal(r.readOwn, 'own data'); blocked('readEscape', /outside the extension folder/);
    blocked('cmdTool', /BLOCKED .*may run only the extension's own commands/); blocked('cmdOther', /BLOCKED .*not other.try/);
    assert.equal(r.cmdAllowed, 'main got command.execute text.upper'); assert.equal(r.cmdOwnDeclared, 'main got command.execute restricted.declared');
    const o = (await h.call({ t: 'call', method: 'executeCommand', params: { command: 'other.try' } })).result;
    for (const k of ['requireCp', 'getBuiltin', 'requireNodeHttp', 'fs', 'esmFs', 'vm', 'createRequire']) assert.equal(o[k], 'ALLOWED', `${k}: ${o[k]}`);
    assert.match(o.killOther, /ESRCH|ALLOWED/); assert.match(o.killSelf, /may not signal/); assert.match(o.binding, /not available/); assert.match(o.cmdOther, /not restricted.try/);
    assert.ok(h.sent.filter((m) => m.t !== 'res' || m.id > 0).every((m) => m.k === 'k1'), 'every host message carries the key from init');
  } finally { await new Promise((r) => { h.cp.once('exit', r); h.cp.disconnect(); }); } // a graceful exit lets the child write its coverage
});

test('extension host: edge cases (concurrent activation, empty results, partial ranges, defaults)', async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tm-exthost-'));
  const dir = writeExt(path.join(root, 'edge'), { 'main.mjs': `
    export async function activate(api) {
      await new Promise((r) => setTimeout(r, 30));
      api.commands.registerCommand('edge.doc', async () => [api.editor.activeDocument === undefined, await api.editor.edit([{ range: {} }])]);
      api.commands.registerCommand('edge.text', () => api.editor.activeDocument.getText({ startLineNumber: 5, startColumn: 1, endLineNumber: 6, endColumn: 3 }) + '|' + api.editor.activeDocument.getText({ startLineNumber: 9, startColumn: 1, endLineNumber: 9, endColumn: 2 }));
      api.languages.registerCompletionItemProvider('x', { provideCompletionItems: () => undefined });
    }` });
  const edits = [];
  const { host, sent, call } = hostHarness([{ id: 'e.edge', dir, main: 'main.mjs', permissions: [], activationEvents: ['onStartup', 'onLanguage:x'] }], { answer: (m) => { edits.push(m.params); return true; } });
  await call({ t: 'init', extensions: [{ id: 'e.edge', dir, main: 'main.mjs', permissions: [], activationEvents: ['onStartup', 'onLanguage:x'] }] });
  const [a, b] = await Promise.all([call({ t: 'activate', event: 'onStartup' }), call({ t: 'activate', event: 'onLanguage:x' })]);
  assert.deepEqual([a.result, b.result], [['e.edge'], ['e.edge']]);
  assert.equal(sent.filter((m) => m.t === 'state' && m.state === 'activating').length, 1, 'activated once');
  await host.onMessage({ t: 'event', name: 'active', data: {} }); await host.onMessage({ t: 'event', name: 'workspace', data: {} });
  const ex = async (command) => (await call({ t: 'call', method: 'executeCommand', params: { command } })).result;
  assert.deepEqual(await ex('edge.doc'), [true, true]); assert.deepEqual(edits[0], { uri: null, edits: [{ range: {}, text: '' }] });
  await host.onMessage({ t: 'event', name: 'docOpen', data: { uri: 'u', path: null, languageId: 'x', version: 1, text: 'a\nb' } });
  await host.onMessage({ t: 'event', name: 'active', data: { uri: 'u' } });
  assert.equal(await ex('edge.text'), '\n|');
  const handle = sent.find((m) => m.method === 'provider.register').params.handle;
  assert.deepEqual((await call({ t: 'call', method: 'provide', params: { handle, uri: 'u' } })).result, []);
  await call({ t: 'call', method: 'deactivate', params: { extension: 'e.edge' } });
  assert.equal(sent.filter((m) => m.t === 'state').at(-1).state, 'inactive');
});
