// Assembles the UI for the Tauri shell into build/web: the protected (obfuscated, hook-free) renderer and core
// modules plus Monaco and xterm.js, with the page's CSP widened for Tauri's own IPC channel only.
// --no-protect: test build for the UI acceptance suite: the plain sources with their test hooks, not obfuscated.
// Never ship it; release builds (CI `package` job) run this script without the flag.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const root = path.resolve(import.meta.dirname, '..');
const out = path.join(root, 'build', 'web');
const unprotected = process.argv.includes('--no-protect');
const prot = unprotected ? path.join(root, 'src') : path.join(root, 'build', 'protected', 'src');
if (!unprotected) execFileSync(process.execPath, [path.join(root, 'scripts', 'protect.mjs')], { cwd: root, stdio: 'inherit' });

fs.rmSync(out, { recursive: true, force: true });
const cp = (from, to, filter) => fs.cpSync(from, to, { recursive: true, filter });
const skipMonaco = (p) => !/[\\/]vs[\\/]nls[\\/]lang|\.d\.ts$|\.map$/.test(p);
cp(path.join(prot, 'renderer'), out);
cp(path.join(prot, 'core'), path.join(out, 'core'));
cp(path.join(root, 'node_modules', 'monaco-editor', 'min'), path.join(out, 'vendor', 'monaco'), skipMonaco);
const xt = path.join(root, 'node_modules', '@xterm');
for (const [pkg, to, files] of [['xterm', 'xterm', ['css/xterm.css', 'lib/xterm.mjs', 'LICENSE']], ['addon-fit', 'xterm-fit', ['lib/addon-fit.mjs', 'LICENSE']]]) {
  for (const f of files) { const dst = path.join(out, 'vendor', to, f); fs.mkdirSync(path.dirname(dst), { recursive: true }); fs.copyFileSync(path.join(xt, pkg, f), dst); }
}

const html = path.join(out, 'index.html');
let s = fs.readFileSync(html, 'utf8');
const before = s;
s = s.replace("connect-src 'self';", "connect-src 'self' ipc: http://ipc.localhost;")
  // Windows serves custom schemes as http://<scheme>.localhost
  .replace(/(img-src [^;]*)textmason-preview:/, '$1textmason-preview: http://textmason-preview.localhost')
  .replace('frame-src textmason-preview:', 'frame-src textmason-preview: http://textmason-preview.localhost')
  .replace('child-src textmason-preview:', 'child-src textmason-preview: http://textmason-preview.localhost');
if (s === before) throw new Error('index.html CSP did not contain the expected connect-src; update scripts/build-web.mjs');
fs.writeFileSync(html, s);

let n = 0, bytes = 0;
(function walk(d) { for (const e of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, e.name); if (e.isDirectory()) walk(p); else { n++; bytes += fs.statSync(p).size; } } })(out);
console.log(`build/web: ${n} files, ${(bytes / 1e6).toFixed(1)} MB${unprotected ? ' [TEST BUILD: unprotected, test hooks kept]' : ''}`);
