// IP-09: generate THIRD_PARTY_NOTICES.md from what the app ships: the npm production dependencies of the UI and the Rust
// crates linked into the executable on any platform. Fails on a crate whose license is not permissive (or MPL-2.0).
const fs = require('fs'); const path = require('path'); const { execSync, execFileSync } = require('child_process');
const LICENSE_FILE = /^(licen[cs]e|copying|notice|unlicense)/i;
let out = '# Third-Party Notices\n\nTextMason is original software. It includes the third-party components below.\n\n';

out += '# User interface\n\n';
const tree = JSON.parse(execSync('npm ls --omit=dev --all --json', { encoding: 'utf8' }));
const names = new Set(); (function walk(d) { for (const [n, v] of Object.entries(d || {})) { names.add(n); walk(v.dependencies); } })(tree.dependencies);
for (const n of [...names].sort()) {
  const dir = path.join('node_modules', n); let pj; try { pj = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8')); } catch { continue; }
  const lf = fs.readdirSync(dir).find((f) => /^licen[cs]e/i.test(f));
  out += `## ${n} ${pj.version}\n\nLicense: ${pj.license || 'see below'}${pj.homepage ? `  \nHomepage: ${pj.homepage}` : ''}\n\n`;
  if (lf) out += '```\n' + fs.readFileSync(path.join(dir, lf), 'utf8').trim() + '\n```\n\n';
  if (n === 'monaco-editor') out += 'Monaco Editor includes the "codicon" glyph font (CC-BY-4.0, © Microsoft Corporation), used only inside the editor component\'s own widgets, and other components listed in its `ThirdPartyNotices.txt`.\n\n';
}

out += '# Spelling dictionary\n\n## dictionary-en\n\n```\n' + fs.readFileSync('crates/tm-spell/dict/LICENSE-dictionary-en', 'utf8').trim() + '\n```\n\n';

// Everything reachable from the app crates through normal dependencies (no build scripts, tests or proc macros).
const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked'], { encoding: 'utf8', maxBuffer: 1 << 28 }));
const pkgs = new Map(meta.packages.map((p) => [p.id, p])); const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
const seen = new Set(); const isMacro = (p) => p.targets.some((t) => t.kind.includes('proc-macro'));
const walkCrate = (id) => { if (seen.has(id) || isMacro(pkgs.get(id))) return; seen.add(id); for (const d of nodes.get(id).deps) if (d.dep_kinds.some((k) => k.kind === null)) walkCrate(d.pkg); };
for (const app of ['textmason', 'textmason-native']) walkCrate(meta.packages.find((p) => p.name === app).id); // the native app replaces the first one
const crates = [...seen].map((id) => pkgs.get(id)).filter((p) => p.source).sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
const OK = /^(MIT(-0)?|Apache-2\.0( WITH LLVM-exception)?|BSD-[123]-Clause|ISC|Zlib|0BSD|CC0-1\.0|Unlicense|Unicode-3\.0|Unicode-DFS-2016|BSL-1\.0|MPL-2\.0|CDLA-Permissive-2\.0|bzip2-1\.0\.6)$/;
const allowed = (l) => (l || '').replace(/[()]/g, '').replace(/\//g, ' OR ').split(/\s+OR\s+/).some((alt) => alt.split(/\s+AND\s+/).every((x) => OK.test(x.trim())));
const bad = crates.filter((p) => !allowed(p.license)); if (bad.length) { console.error('Licenses to review:', bad.map((p) => `${p.name} ${p.version}: ${p.license}`)); process.exit(1); }
out += '# Rust libraries\n\nSource code of every crate, including those under MPL-2.0, is available from https://crates.io.\n\n| Crate | Version | License |\n|---|---|---|\n';
for (const p of crates) out += `| [${p.name}](https://crates.io/crates/${p.name}/${p.version}) | ${p.version} | ${p.license} |\n`;
const texts = new Map(); // identical license texts are printed once
for (const p of crates) {
  const dir = path.dirname(p.manifest_path);
  for (const f of fs.readdirSync(dir).filter((x) => LICENSE_FILE.test(x) && fs.statSync(path.join(dir, x)).isFile())) {
    const text = fs.readFileSync(path.join(dir, f), 'utf8').replace(/\r/g, '').trim(); const key = text.replace(/\s+/g, ' ');
    if (!texts.has(key)) texts.set(key, { text, used: new Set() }); texts.get(key).used.add(p.name);
  }
}
out += '\n## License texts\n\n';
for (const { text, used } of texts.values()) out += `### ${[...used].join(', ')}\n\n~~~\n${text}\n~~~\n\n`;
fs.writeFileSync('THIRD_PARTY_NOTICES.md', out); console.log(`Wrote THIRD_PARTY_NOTICES.md: ${names.size} npm packages, ${crates.length} crates, ${texts.size} license texts, ${(out.length / 1024).toFixed(0)} KB`);
