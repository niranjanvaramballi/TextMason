// IP-09: generate THIRD_PARTY_NOTICES.md from production dependencies.
const fs = require('fs'); const path = require('path'); const { execSync } = require('child_process');
const tree = JSON.parse(execSync('npm ls --omit=dev --all --json', { encoding: 'utf8' }));
const names = new Set(); (function walk(d) { for (const [n, v] of Object.entries(d || {})) { names.add(n); walk(v.dependencies); } })(tree.dependencies);
let out = '# Third-Party Notices\n\nTextMason is original software. It bundles the following third-party components.\n\n';
out += '## Electron\n\nTextMason runs on the Electron runtime (MIT), which includes Chromium and Node.js. Their licenses, including the LGPL-2.1 license of the dynamically linked FFmpeg library, ship unmodified in the `LICENSES.chromium.html` and `LICENSE` files next to the application executable.\n\n';
for (const n of [...names].sort()) {
  const dir = path.join('node_modules', n); let pj; try { pj = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8')); } catch { continue; }
  const lf = fs.readdirSync(dir).find((f) => /^licen[cs]e/i.test(f));
  out += `## ${n} ${pj.version}\n\nLicense: ${pj.license || 'see below'}${pj.homepage ? `  \nHomepage: ${pj.homepage}` : ''}\n\n`;
  if (lf) out += '```\n' + fs.readFileSync(path.join(dir, lf), 'utf8').trim() + '\n```\n\n';
  if (n === 'monaco-editor') out += 'Monaco Editor includes the "codicon" glyph font (CC-BY-4.0, © Microsoft Corporation), used only inside the editor component\'s own widgets, and other components listed in `node_modules/monaco-editor/ThirdPartyNotices.txt`, which is shipped with the application.\n\n';
}
fs.writeFileSync('THIRD_PARTY_NOTICES.md', out); console.log('Wrote THIRD_PARTY_NOTICES.md for', names.size, 'packages');
