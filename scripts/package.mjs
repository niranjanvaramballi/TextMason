// Release packaging: protect → electron-builder (unpacked) → sign binaries → installers → sign installers → verify.
//   node scripts/package.mjs [linux] [win] [mac]       (default: all three)
// Requires a passing release gate (electron-builder's beforePack hook checks reports/verify-summary.json).
//
// Signing (optional; without credentials the build is unsigned, or ad-hoc signed on macOS):
//   Windows Authenticode: TEXTMASON_WIN_PFX (path to .pfx), TEXTMASON_WIN_PFX_PASSWORD
//                         [TEXTMASON_TIMESTAMP_URL, default http://timestamp.digicert.com; 'none' skips (tests only)]
//                         Uses signtool.exe on Windows, osslsigncode elsewhere.
//   macOS Developer ID:   TEXTMASON_MAC_P12, TEXTMASON_MAC_P12_PASSWORD (rcodesign, hardened runtime + entitlements)
//   macOS notarization:   TEXTMASON_NOTARY_KEY (App Store Connect API key JSON from `rcodesign encode-app-store-connect-api-key`)
//   TEXTMASON_REQUIRE_SIGNING=1 makes missing credentials an error (use for public releases).
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import crypto from 'node:crypto';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')), '..');
const pkg = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const V = pkg.version; const dist = path.join(root, 'dist'); const env = process.env;
const requireSigning = env.TEXTMASON_REQUIRE_SIGNING === '1';
const rcodesign = [path.join(os.homedir(), '.cargo', 'bin', 'rcodesign'), 'rcodesign'].find((p) => p === 'rcodesign' || fs.existsSync(p));

function run(cmd, args, opts = {}) {
  console.log(`$ ${cmd} ${args.map((a) => (/\s/.test(a) ? JSON.stringify(a) : a)).join(' ').replace(/(-pass|--p12-password|PASSWORD=)\s*\S+/gi, '$1 ***')}`);
  const r = spawnSync(cmd, args, { cwd: root, stdio: 'inherit', ...opts });
  if (r.status !== 0) throw new Error(`${path.basename(cmd)} failed (${r.error?.message || `exit ${r.status}`})`);
}
const builder = (...args) => run(process.execPath, [path.join(root, 'node_modules', 'electron-builder', 'cli.js'), ...args, '--publish', 'never']);
const missing = (what) => { if (requireSigning) throw new Error(`${what} credentials are required (TEXTMASON_REQUIRE_SIGNING=1)`); console.warn(`!! ${what}: no credentials, building unsigned`); return false; };
const walk = (dir) => fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(path.join(dir, e.name)) : [path.join(dir, e.name)]));

// ---------------------------------------------------------------- Windows
const winSignable = (f) => /\.(exe|dll|node|msi)$/i.test(f);
export function signWindows(files) {
  if (!env.TEXTMASON_WIN_PFX) return missing('Windows code signing');
  const ts = env.TEXTMASON_TIMESTAMP_URL || 'http://timestamp.digicert.com';
  for (const f of files) {
    if (process.platform === 'win32') run('signtool', ['sign', '/f', env.TEXTMASON_WIN_PFX, '/p', env.TEXTMASON_WIN_PFX_PASSWORD || '', '/fd', 'sha256', ...(ts === 'none' ? [] : ['/tr', ts, '/td', 'sha256']), '/d', 'TextMason', f]);
    else {
      const out = `${f}.signed`;
      run('osslsigncode', ['sign', '-pkcs12', env.TEXTMASON_WIN_PFX, '-pass', env.TEXTMASON_WIN_PFX_PASSWORD || '', '-h', 'sha256', '-n', 'TextMason', '-i', 'https://textmason.app', ...(ts === 'none' ? [] : ['-ts', ts]), '-in', f, '-out', out]);
      fs.renameSync(out, f);
    }
  }
  for (const f of files) run(process.platform === 'win32' ? 'signtool' : 'osslsigncode', process.platform === 'win32' ? ['verify', '/pa', f] : ['verify', '-in', f, '-ignore-cdp']);
  return true;
}

/** WiX fragment for every file under `dir` (directories nested, GUIDs derived from the path so upgrades are stable). */
export function wixFiles(dir) {
  const guid = (s) => { const h = crypto.createHash('sha1').update('textmason:' + s).digest('hex'); return `${h.slice(0, 8)}-${h.slice(8, 12)}-5${h.slice(13, 16)}-a${h.slice(17, 20)}-${h.slice(20, 32)}`.toUpperCase(); };
  const id = (p, s) => p + crypto.createHash('md5').update(s).digest('hex').toUpperCase();
  const esc = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;');
  const refs = [];
  const emit = (rel, depth) => {
    const pad = '  '.repeat(depth); let out = '';
    for (const e of fs.readdirSync(path.join(dir, rel), { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) out += `${pad}<Directory Id="${id('dir', r)}" Name="${esc(e.name)}">\n${emit(r, depth + 1)}${pad}</Directory>\n`;
      else { const c = id('cmp', r); refs.push(c); out += `${pad}<Component Id="${c}" Guid="${guid(r)}" Win64="$(var.Win64)"><File Id="${id('fil', r)}" KeyPath="yes" Source="$(var.SourceDir)/${esc(r)}"/></Component>\n`; }
    }
    return out;
  };
  const tree = emit('', 3);
  return `<?xml version="1.0" encoding="utf-8"?>\n<Wix xmlns="http://schemas.microsoft.com/wix/2006/wi">\n  <Fragment>\n    <DirectoryRef Id="INSTALLDIR">\n${tree}    </DirectoryRef>\n  </Fragment>\n  <Fragment>\n    <ComponentGroup Id="CG_App">\n${refs.map((r) => `      <ComponentRef Id="${r}"/>`).join('\n')}\n    </ComponentGroup>\n  </Fragment>\n</Wix>\n`;
}

function packageWindows() {
  builder('--win', 'dir', '--x64');
  const app = path.join(dist, 'win-unpacked');
  const signed = signWindows(walk(app).filter(winSignable));
  const zip = path.join(dist, `TextMason-${V}-win-x64.zip`); fs.rmSync(zip, { force: true });
  run('zip', ['-qr9', zip, '.'], { cwd: app });
  const nsisRoot = fs.readdirSync(path.join(os.homedir(), '.cache', 'electron-builder')).find((d) => d.startsWith('nsis-') && !d.includes('resources'));
  const nsisDir = path.join(os.homedir(), '.cache', 'electron-builder', nsisRoot); const nsis = fs.readdirSync(nsisDir).map((d) => path.join(nsisDir, d)).find((d) => fs.existsSync(path.join(d, 'linux', 'makensis'))) || nsisDir;
  const exe = path.join(dist, `TextMason-Setup-${V}-x64.exe`);
  run(process.platform === 'win32' ? 'makensis' : path.join(nsis, 'linux', 'makensis'), [`-DVERSION=${V}`, `-DSRC=${app}`, `-DOUT=${exe}`, `-DICON=${path.join(root, 'build', 'icon.ico')}`, `-DLICENSEFILE=${path.join(root, 'LICENSE')}`, path.join(root, 'build', 'nsis', 'installer.nsi')], { env: { ...env, NSISDIR: nsis } });
  fs.writeFileSync(path.join(root, 'build', 'msi', 'files.wxs'), wixFiles(app));
  const msi = path.join(dist, `TextMason-${V}-x64.msi`);
  run('wixl', ['--arch', 'x64', '-D', `Version=${V}`, '-D', 'Win64=yes', '-D', `SourceDir=${app}`, '-D', `IconFile=${path.join(root, 'build', 'icon.ico')}`, '-o', msi, path.join(root, 'build', 'msi', 'product.wxs'), path.join(root, 'build', 'msi', 'files.wxs')]);
  if (signed) signWindows([exe, msi]);
  return [exe, msi, zip];
}

// ---------------------------------------------------------------- macOS
function packageMac() {
  // node-pty's macOS helper is published without the execute bit; a signed app cannot fix that at runtime
  for (const d of fs.readdirSync(path.join(root, 'node_modules', 'node-pty', 'prebuilds')).filter((x) => x.startsWith('darwin-'))) fs.chmodSync(path.join(root, 'node_modules', 'node-pty', 'prebuilds', d, 'spawn-helper'), 0o755);
  builder('--mac', 'dir', '--x64', '--arm64', '-c.mac.identity=null');
  const out = [];
  for (const [arch, dir] of [['x64', 'mac'], ['arm64', 'mac-arm64']]) {
    const app = path.join(dist, dir, 'TextMason.app'); const ent = path.join(root, 'build', 'entitlements.mac.plist');
    if (env.TEXTMASON_MAC_P12) run(rcodesign, ['sign', '--p12-file', env.TEXTMASON_MAC_P12, '--p12-password', env.TEXTMASON_MAC_P12_PASSWORD || '', '--code-signature-flags', 'runtime', '--entitlements-xml-path', ent, ...(env.TEXTMASON_TIMESTAMP_URL === 'none' ? ['--timestamp-url', 'none'] : ['--for-notarization']), app]);
    else { missing('macOS Developer ID'); run(rcodesign, ['sign', app]); } // ad-hoc: required to launch on Apple silicon
    if (env.TEXTMASON_MAC_P12 && env.TEXTMASON_NOTARY_KEY) run(rcodesign, ['notary-submit', '--api-key-path', env.TEXTMASON_NOTARY_KEY, '--staple', app]);
    else if (env.TEXTMASON_MAC_P12) missing('macOS notarization');
    if (env.TEXTMASON_MAC_P12) run(rcodesign, ['verify', path.join(app, 'Contents', 'MacOS', 'TextMason')]); // rcodesign cannot verify ad-hoc signatures (no CMS)
    const zip = path.join(dist, `TextMason-${V}-mac-${arch}.zip`); fs.rmSync(zip, { force: true });
    run('zip', ['-qry9', '--symlinks', zip, 'TextMason.app'], { cwd: path.dirname(app) });
    out.push(zip);
  }
  return out;
}

function packageLinux() { builder('--linux', 'AppImage', '--x64'); return [path.join(dist, `TextMason-${V}-linux-x86_64.AppImage`)]; }

if (import.meta.url === `file://${process.argv[1]}` || process.argv[1]?.endsWith('package.mjs')) {
  const targets = process.argv.slice(2).length ? process.argv.slice(2) : ['linux', 'win', 'mac'];
  run(process.execPath, [path.join(root, 'scripts', 'protect.mjs')]);
  const files = [];
  for (const t of targets) files.push(...({ linux: packageLinux, win: packageWindows, mac: packageMac }[t] || (() => { throw new Error(`unknown target ${t}`); }))());
  console.log('\nArtifacts:'); for (const f of files) console.log(`  ${path.basename(f)}  ${(fs.statSync(f).size / 1048576).toFixed(1)} MB`);
}
