// IP-02: fail the build if a production dependency is not under an allowed license.
const { execSync } = require('child_process');
const fs = require('fs'); const path = require('path');
const ALLOWED = new Set(['MIT', 'BSD-2-Clause', 'BSD-3-Clause', 'Apache-2.0', 'ISC', '0BSD', 'CC0-1.0', 'Unlicense', 'BlueOak-1.0.0', 'Python-2.0', 'CC-BY-3.0', 'CC-BY-4.0', 'OFL-1.1']);
// Packages shipped only as part of monaco-editor's prebuilt `min` bundle are covered by Monaco's ThirdPartyNotices.txt.
const tree = JSON.parse(execSync('npm ls --omit=dev --all --json', { encoding: 'utf8' }));
const seen = new Map();
(function walk(deps) { for (const [name, d] of Object.entries(deps || {})) { if (seen.has(name)) continue; const pj = path.join('node_modules', name, 'package.json'); let lic = 'UNKNOWN'; try { const p = JSON.parse(fs.readFileSync(pj, 'utf8')); lic = typeof p.license === 'string' ? p.license : p.license?.type || (p.licenses || []).map((l) => l.type).join(' OR ') || 'UNKNOWN'; } catch {} seen.set(name, { version: d.version, license: lic }); walk(d.dependencies); } })(tree.dependencies);
// Packages whose license field uses a non-SPDX word, reviewed by hand: the exact expression it must still have.
const REVIEWED = { 'dictionary-en': '(MIT AND BSD)' }; // SCOWL word list: permissive BSD-style terms (see its license file)
const ok = (lic, name) => REVIEWED[name] === lic || lic.replace(/[()]/g, '').split(/\s+OR\s+/i).some((alt) => alt.split(/\s+AND\s+/i).every((x) => ALLOWED.has(x.trim())));
let bad = 0;
for (const [name, { version, license }] of seen) { const pass = ok(license, name); if (!pass) bad++; console.log(`${pass ? 'ok  ' : 'FAIL'} ${name}@${version}  ${license}`); }
console.log('\nDocumented exceptions (IP-02): Electron runtime (Chromium incl. LGPL-2.1 FFmpeg, dynamically linked, unmodified); Monaco codicon font (CC-BY-4.0, attribution in notices); dictionary-en (MIT code, SCOWL word list under BSD-style terms).');
if (bad) { console.error(`\n${bad} dependency(ies) with disallowed licenses`); process.exit(1); }
console.log(`\nAll ${seen.size} production dependencies use allowed licenses.`);
