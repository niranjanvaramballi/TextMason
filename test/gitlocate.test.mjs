import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { locateGit, gitCandidates, gitInstallHint, gitVersion, createGitLocator, pathKey } from '../src/main/gitLocate.mjs';

const has = (...files) => (p) => files.includes(p);

test('Windows: Git outside PATH is found in Program Files, the setting wins, relative PATH entries are ignored', () => {
  const env = { Path: 'C:\\Windows\\System32;bin', ProgramFiles: 'C:\\Program Files', LOCALAPPDATA: 'C:\\Users\\n\\AppData\\Local' };
  const cmd = 'C:\\Program Files\\Git\\cmd\\git.exe';
  assert.deepEqual(locateGit({ platform: 'win32', env, exists: has(cmd), readdir: () => [] }), { path: cmd, source: 'install' });
  assert.deepEqual(locateGit({ platform: 'win32', env, exists: has(cmd, 'D:\\Tools\\git.exe'), setting: '"D:\\Tools\\git.exe"', readdir: () => [] }), { path: 'D:\\Tools\\git.exe', source: 'setting' });
  // a setting that does not exist falls back to the search
  assert.equal(locateGit({ platform: 'win32', env, exists: has(cmd), setting: 'D:\\gone\\git.exe', readdir: () => [] }).source, 'install');
  assert.equal(locateGit({ platform: 'win32', env, exists: has('bin\\git.exe'), readdir: () => [] }), null);
  assert.deepEqual(locateGit({ platform: 'win32', env: { Path: 'C:\\Git\\cmd' }, exists: has('C:\\Git\\cmd\\git.exe'), readdir: () => [] }), { path: 'C:\\Git\\cmd\\git.exe', source: 'path' });
});

test('Windows candidates include user installs, Scoop and the newest GitHub Desktop', () => {
  const list = gitCandidates({ platform: 'win32', env: { ProgramFiles: 'C:\\Program Files', LOCALAPPDATA: 'L:', USERPROFILE: 'U:' }, readdir: () => ['app-3.4.10', 'app-3.4.9', 'other'] });
  assert.ok(list.includes('L:\\Programs\\Git\\cmd\\git.exe'));
  assert.ok(list.includes('U:\\scoop\\apps\\git\\current\\cmd\\git.exe'));
  const desk = list.filter((p) => p.includes('GitHubDesktop'));
  assert.deepEqual(desk.map((p) => p.split('\\')[2]), ['app-3.4.10', 'app-3.4.9']);
  assert.ok(gitCandidates({ platform: 'win32', env: {}, home: 'C:\\Users\\n', readdir: () => [] }).includes('C:\\Users\\n\\AppData\\Local\\Programs\\Git\\cmd\\git.exe'));
});

test('macOS: Homebrew and Command Line Tools come before the /usr/bin stub; the stub is the last resort', () => {
  const env = { PATH: '/usr/bin:/bin' };
  assert.equal(locateGit({ platform: 'darwin', env, exists: has('/usr/bin/git', '/opt/homebrew/bin/git') }).path, '/opt/homebrew/bin/git');
  assert.equal(locateGit({ platform: 'darwin', env, exists: has('/usr/bin/git', '/Library/Developer/CommandLineTools/usr/bin/git') }).path, '/Library/Developer/CommandLineTools/usr/bin/git');
  assert.deepEqual(locateGit({ platform: 'darwin', env, exists: has('/usr/bin/git') }), { path: '/usr/bin/git', source: 'path' });
  assert.equal(locateGit({ platform: 'darwin', env: {}, exists: () => false }), null);
  assert.equal(locateGit({ platform: 'linux', env: {}, exists: has('/usr/bin/git') }).source, 'install');
  assert.equal(locateGit({ platform: 'linux', env: { PATH: '/opt/x:/usr/bin' }, exists: has('/usr/bin/git') }).source, 'path');
});

test('install hints name the right installer for each platform', () => {
  assert.match(gitInstallHint('win32'), /git-scm\.com.*winget/);
  assert.match(gitInstallHint('darwin'), /xcode-select --install.*brew install git/);
  assert.match(gitInstallHint('linux'), /apt install git/);
  assert.match(gitInstallHint(), /Locate Git Executable/);
});

test('gitVersion reports the version, the macOS stub and other failures', async () => {
  const fake = (err, stdout, stderr) => (_b, _a, _o, cb) => cb(err, stdout, stderr);
  assert.equal(await gitVersion('git', { execFile: fake(null, 'git version 2.47.1\n', '') }), 'git version 2.47.1');
  await assert.rejects(gitVersion('/usr/bin/git', { execFile: fake(new Error('x'), '', 'xcrun: error: invalid active developer path') }), /xcode-select --install/);
  await assert.rejects(gitVersion('x', { execFile: fake(null, 'hello', '') }), /Cannot run x: hello/);
  await assert.rejects(gitVersion('x', { execFile: fake(new Error('spawn x ENOENT'), '', '') }), /Cannot run x: spawn x ENOENT/);
  await assert.rejects(gitVersion('x', { execFile: fake(null, '', '') }), /no output/);
  await assert.rejects(gitVersion(path.join(os.tmpdir(), 'no-such-git-' + process.pid)), /Cannot run/);
});

test('the locator caches, adds a Git found outside PATH to PATH once, and looks again after invalidate()', () => {
  let calls = 0; let answer = { path: 'C:\\Program Files\\Git\\cmd\\git.exe', source: 'install' };
  const env = { Path: 'C:\\Windows' };
  const loc = createGitLocator({ platform: 'win32', env, locate: () => { calls++; return answer; } });
  assert.equal(loc.resolve(), answer.path); loc.resolve();
  assert.equal(calls, 1);
  assert.equal(env.Path, 'C:\\Windows;C:\\Program Files\\Git\\cmd');
  loc.invalidate(); assert.deepEqual(loc.info(), answer); assert.equal(calls, 2);
  assert.equal(env.Path, 'C:\\Windows;C:\\Program Files\\Git\\cmd'); // not added twice
  answer = null; loc.invalidate(); assert.equal(loc.resolve(), null); assert.equal(loc.info(), null);
  const env2 = {}; createGitLocator({ platform: 'linux', env: env2, locate: () => ({ path: '/opt/git/bin/git', source: 'setting' }) }).resolve();
  assert.equal(env2.PATH, '/opt/git/bin');
  const env3 = { PATH: '/usr/bin' }; createGitLocator({ platform: 'linux', env: env3, locate: () => ({ path: '/usr/bin/git', source: 'path' }) }).resolve();
  assert.equal(env3.PATH, '/usr/bin');
  assert.equal(pathKey({ Path: 'x' }), 'Path'); assert.equal(pathKey({}), 'PATH');
});

test('defaults: the real machine resolves Git with the default helpers', () => {
  const hit = locateGit(); // the CI and dev machines have Git on PATH
  assert.ok(hit && fs.existsSync(hit.path), JSON.stringify(hit));
  assert.ok(Array.isArray(gitCandidates()));
  assert.equal(createGitLocator({ env: {}, locate: () => null }).resolve(), null);
});

test('the Git service asks the locator each time and reports a missing Git with the install hint', async () => {
  const { createGit } = await import('../src/main/git.mjs');
  let missing = 0; let bin = null;
  const git = createGit({ bin: () => bin, onMissing: () => missing++, missingHint: 'Install it.' });
  await assert.rejects(git.root(os.tmpdir()), (e) => e.code === 'ENOGIT' && e.message === 'Git was not found. Install it.');
  await assert.rejects(git.clone('https://example.invalid/r.git', os.tmpdir(), 'tm-clone-' + process.pid), (e) => e.code === 'ENOGIT');
  bin = path.join(os.tmpdir(), 'no-such-git-' + process.pid); // set but gone: reported once per failed start
  await assert.rejects(git.root(os.tmpdir()), (e) => e.code === 'ENOGIT');
  await assert.rejects(git.init(path.join(os.tmpdir(), 'tm-init-' + process.pid)), (e) => e.code === 'ENOGIT');
  assert.equal(missing, 2);
});
