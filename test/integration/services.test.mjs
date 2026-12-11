// Integration tests: main-process services against the real file system and real child processes.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { FileService, FileWatcher, norm, CHUNK } from '../../src/main/fileService.mjs';
import { Stores, HotExit, DEFAULT_SETTINGS, STORE_NAMES, stripJsonComments } from '../../src/main/stores.mjs';
import { ToolService, TerminalService } from '../../src/main/processes.mjs';

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'es-int-'));
const settings = { ...DEFAULT_SETTINGS, 'files.largeFileThresholdMB': 1 };
const svc = new FileService({ backupDir: path.join(tmp, 'Backups'), getSettings: () => settings });
const P = (n) => path.join(tmp, n);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

test('FileService: read detects encoding, EOL, mixed EOL, readonly flag', async () => {
  fs.writeFileSync(P('a.txt'), 'one\r\ntwo\r\n');
  let r = await svc.read(P('a.txt'));
  assert.equal(r.encoding, 'utf8'); assert.equal(r.eol, 'CRLF'); assert.equal(r.mixedEol, false); assert.equal(r.text, 'one\r\ntwo\r\n'); assert.equal(r.lossless, true);
  fs.writeFileSync(P('mixed.txt'), 'a\r\nb\nc');
  r = await svc.read(P('mixed.txt')); assert.equal(r.mixedEol, true);
  fs.writeFileSync(P('empty.txt'), '');
  r = await svc.read(P('empty.txt')); assert.ok(['LF', 'CRLF'].includes(r.eol)); assert.equal(r.text, '');
  await assert.rejects(svc.read(tmp), /directory/);
});
test('FileService: binary and large descriptors; force + explicit encoding', async () => {
  fs.writeFileSync(P('b.bin'), Buffer.from([1, 0, 2, 0, 0, 0, 3]));
  assert.equal((await svc.read(P('b.bin'))).binary, true);
  assert.equal(typeof (await svc.read(P('b.bin'), { force: true })).text, 'string');
  fs.writeFileSync(P('big.txt'), 'x'.repeat(1.5 * 1024 * 1024));
  const r = await svc.read(P('big.txt')); assert.equal(r.large, true); assert.equal(r.text, undefined);
  const lat = Buffer.from([0x63, 0x61, 0x66, 0xe9]); fs.writeFileSync(P('l.txt'), lat);
  assert.equal((await svc.read(P('l.txt'), { encoding: 'iso88591' })).text, 'café');
});
test('FileService: chunked read for text larger than one IPC chunk', async () => {
  settings['files.largeFileThresholdMB'] = 64;
  const text = 'ab\n'.repeat(Math.ceil((CHUNK + 1000) / 3)); fs.writeFileSync(P('chunk.txt'), text);
  const r = await svc.read(P('chunk.txt')); assert.ok(r.chunked); assert.equal(r.text, undefined);
  let out = ''; for (let i = 0; i < r.chunked.count; i++) out += svc.readChunk(r.chunked.id, i);
  assert.equal(out, text); assert.throws(() => svc.readChunk(r.chunked.id, 0), /expired/);
  settings['files.largeFileThresholdMB'] = 1;
});
test('FileService: safe save writes in place, keeps backups (max 3), converts EOL, preserves inode', async () => {
  fs.writeFileSync(P('s.txt'), 'old');
  const ino = fs.statSync(P('s.txt')).ino;
  for (let i = 0; i < 5; i++) { const r = await svc.write(P('s.txt'), `v${i}\nline`, { encoding: 'utf8', eol: 'CRLF' }); assert.equal(r.ok, true); }
  assert.equal(fs.readFileSync(P('s.txt'), 'utf8'), 'v4\r\nline');
  assert.equal(fs.statSync(P('s.txt')).ino, ino, 'in-place write keeps the same file (hard links / ACLs preserved)');
  const backups = fs.readdirSync(path.join(tmp, 'Backups')).filter((f) => f.includes('s.txt'));
  assert.ok(backups.length >= 1 && backups.length <= 3, 'backups pruned to 3: ' + backups.length);
  await svc.write(P('s.txt'), 'short', { encoding: 'utf8' }); assert.equal(fs.readFileSync(P('s.txt'), 'utf8'), 'short', 'truncated after shorter write');
});
test('FileService: CR line endings, UTF-16 BOM, new file in new folder (temp+rename)', async () => {
  await svc.write(P('cr.txt'), 'a\nb', { encoding: 'utf8', eol: 'CR' }); assert.equal(fs.readFileSync(P('cr.txt'), 'utf8'), 'a\rb');
  await svc.write(P('u16.txt'), 'hé', { encoding: 'utf16le' }); assert.deepEqual([...fs.readFileSync(P('u16.txt'))], [0xff, 0xfe, 0x68, 0, 0xe9, 0]);
  const r = await svc.write(P('deep/new/file.txt'), 'x', {}); assert.equal(r.ok, true); assert.equal(fs.readFileSync(P('deep/new/file.txt'), 'utf8'), 'x');
  assert.ok(!fs.readdirSync(P('deep/new')).some((f) => f.includes('textmason-tmp')), 'no temp files left');
});
test('FileService: unrepresentable chars -> ask / utf8 / replace', async () => {
  let r = await svc.write(P('w.txt'), 'naïve ✓', { encoding: 'windows1252' }); assert.equal(r.ok, false); assert.deepEqual(r.chars, ['✓']);
  r = await svc.write(P('w.txt'), 'naïve ✓', { encoding: 'windows1252', onUnrepresentable: 'utf8' }); assert.equal(r.encoding, 'utf8'); assert.equal(fs.readFileSync(P('w.txt'), 'utf8'), 'naïve ✓');
  r = await svc.write(P('w.txt'), 'naïve ✓', { encoding: 'windows1252', onUnrepresentable: 'replace' }); assert.equal(r.ok, true); assert.equal(fs.readFileSync(P('w.txt'))[2], 0xef);
});
test('FileService: read-only file requires confirmation, then saves', { skip: process.getuid?.() === 0 ? 'root ignores file modes' : false }, async () => {
  fs.writeFileSync(P('ro.txt'), 'x'); fs.chmodSync(P('ro.txt'), 0o444);
  assert.equal((await svc.write(P('ro.txt'), 'y', {})).error, 'readonly');
  assert.equal((await svc.write(P('ro.txt'), 'y', { clearReadonly: true })).ok, true);
});
test('FileService: read-only detection via mode bits (also as root)', async () => {
  fs.writeFileSync(P('ro2.txt'), 'x'); fs.chmodSync(P('ro2.txt'), 0o444);
  assert.equal((await svc.stat(P('ro2.txt'))).readonly, true);
  assert.equal((await svc.write(P('ro2.txt'), 'y', {})).error, 'readonly');
  assert.equal((await svc.write(P('ro2.txt'), 'y', { clearReadonly: true })).ok, true);
  assert.equal(fs.readFileSync(P('ro2.txt'), 'utf8'), 'y');
});
test('FileService: chunked write, own-write detection, bytes, list, mkdir/create/rename, encoding sniff', async () => {
  const id = svc.writeBegin(); svc.writeChunk(id, 'hello '); svc.writeChunk(id, 'world');
  const r = await svc.writeEnd(id, P('cw.txt'), { encoding: 'utf8' }); assert.equal(fs.readFileSync(P('cw.txt'), 'utf8'), 'hello world');
  const st = fs.statSync(P('cw.txt')); assert.equal(svc.isOwnWrite(P('cw.txt'), st), true); assert.equal(svc.isOwnWrite(P('a.txt'), fs.statSync(P('a.txt'))), false);
  assert.deepEqual([...(await svc.readBytes(P('cw.txt'), 6, 5))], [...Buffer.from('world')]);
  await svc.mkdir(P('dir/sub')); await svc.createFile(P('dir/z.txt')); await assert.rejects(svc.createFile(P('dir/z.txt')));
  await svc.rename(P('dir/z.txt'), P('dir/a.txt'));
  const list = await svc.list(P('dir')); assert.deepEqual(list.map((e) => [e.name, e.isDir]), [['sub', true], ['a.txt', false]]);
  assert.equal(await svc.detectEncodingOf(P('u16.txt')), 'utf16le');
  assert.equal((await svc.stat(P('nope'))).exists, false); assert.equal(r.ok, true);
  assert.equal(norm('/a/B/../c'), process.platform === 'linux' ? '/a/c' : path.resolve('/a/c').toLowerCase());
});
test('FileWatcher: reports external changes to watched files only (debounced)', async () => {
  fs.writeFileSync(P('watch.txt'), '1'); fs.writeFileSync(P('other.txt'), '1');
  const seen = []; const w = new FileWatcher((p) => seen.push(path.basename(p)));
  w.setFiles([P('watch.txt')]); await sleep(100);
  fs.writeFileSync(P('watch.txt'), '2'); fs.writeFileSync(P('watch.txt'), '3'); fs.writeFileSync(P('other.txt'), '2');
  await sleep(600); w.setFiles([]); w.dispose();
  assert.deepEqual(seen, ['watch.txt'], 'one debounced event for the watched file: ' + seen);
});

test('Stores: defaults, persistence, settings migration, JSONC, export/import, unknown store', () => {
  const dir = path.join(tmp, 'User'); const s = new Stores(dir);
  assert.equal(s.settings()['editor.tabSize'], 4); assert.ok(STORE_NAMES.includes('clips'));
  s.set('settings', { 'editor.tabSize': 2 }); assert.equal(new Stores(dir).settings()['editor.tabSize'], 2);
  assert.equal(new Stores(dir).settings()['editor.fontSize'], 14, 'missing keys filled from defaults');
  fs.writeFileSync(path.join(dir, 'recent.json'), '{ // comment\n "files": ["x"], "folders": [], }');
  assert.deepEqual(new Stores(dir).get('recent').files, ['x']);
  fs.writeFileSync(path.join(dir, 'tools.json'), '{ broken');
  assert.ok(new Stores(dir).get('tools').tools.length > 0, 'corrupt file falls back to defaults');
  const exp = s.exportAll(); assert.equal(exp.textmasonBackup, 1); assert.equal(exp.session, undefined);
  const s2 = new Stores(path.join(tmp, 'User2')); s2.importAll({ ...exp, settings: { ...exp.settings, 'editor.tabSize': 8 } }); assert.equal(s2.settings()['editor.tabSize'], 8);
  assert.throws(() => s2.importAll({}), /backup/); assert.throws(() => s.get('nope'), /unknown/); assert.throws(() => s.set('nope', {}), /unknown/);
  assert.deepEqual(s.defaults('keybindings'), []);
  assert.equal(stripJsonComments('{"a":"x//y"}'), '{"a":"x//y"}');
});
test('HotExit: write/list/remove/clearExcept and corrupt entries ignored', async () => {
  const h = new HotExit(path.join(tmp, 'HotExit'));
  await h.write('doc/1', { id: 'doc/1', text: 'a' }); await h.write('doc2', { id: 'doc2', text: 'b' });
  fs.writeFileSync(path.join(tmp, 'HotExit', 'bad.json'), '{');
  assert.deepEqual((await h.list()).map((j) => j.id).sort(), ['doc/1', 'doc2']);
  await h.clearExcept(['doc2']); assert.deepEqual((await h.list()).map((j) => j.id), ['doc2']);
  await h.remove('doc2'); await h.remove('missing'); assert.equal((await h.list()).length, 0);
});

test('ToolService: run with output capture, exit code, kill; text filter; bad cwd falls back', async () => {
  const events = []; const t = new ToolService((ch, p) => events.push([ch, p]));
  const id = t.run({ command: 'node -e "console.log(\'out\'); console.error(\'err\'); process.exit(3)"', cwd: tmp });
  await new Promise((r) => { const iv = setInterval(() => { if (events.some((e) => e[0] === 'tool:exit')) { clearInterval(iv); r(); } }, 20); });
  const out = events.filter((e) => e[0] === 'tool:output').map((e) => e[1].stream + ':' + e[1].data.trim());
  assert.ok(out.includes('stdout:out') && out.includes('stderr:err'), JSON.stringify(out));
  assert.equal(events.find((e) => e[0] === 'tool:exit')[1].code, 3); assert.equal(events[0][1].id, id);
  const f = await t.filter({ command: 'node -e "process.stdin.pipe(process.stdout)"', input: 'zz', cwd: '/definitely/missing' }); assert.equal(f.stdout, 'zz');
  const long = t.run({ command: 'node -e "setTimeout(()=>{},10000)"' }); assert.equal(t.kill(long), true); assert.equal(t.kill(9999), false);
  const to = await t.filter({ command: 'node -e "setTimeout(()=>{},5000)"', input: '', timeoutMs: 200 }); assert.notEqual(to.code, 0);
});
test('TerminalService: shell round trip, write, exit, kill', async () => {
  const ev = []; const term = new TerminalService((ch, p) => ev.push([ch, p]), () => ({ 'terminal.shell.linux': '/bin/sh', 'terminal.shell.osx': '/bin/sh', 'terminal.shell.windows': 'cmd.exe' }));
  const { id, shell } = term.create({ cwd: tmp }); assert.ok(shell);
  term.write(id, 'echo hello-$((40+2))\n'); term.write(id, 'exit 0\n');
  await new Promise((r) => { const iv = setInterval(() => { if (ev.some((e) => e[0] === 'term:exit')) { clearInterval(iv); r(); } }, 20); });
  assert.ok(ev.filter((e) => e[0] === 'term:data').map((e) => e[1].data).join('').includes('hello-42'));
  assert.equal(term.write(id, 'x'), false); assert.equal(term.kill(id), false);
  const t2 = term.create({}); assert.equal(term.kill(t2.id), true); term.dispose();
});
