// electron-builder beforePack hook: refuse to package unless the release gate (scripts/verify.mjs)
// passed after the last change to src/ or test/. Covers direct electron-builder calls too.
const fs = require('node:fs');
const path = require('node:path');

const root = path.join(__dirname, '..');
function newest(dir) {
  let t = 0;
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    t = Math.max(t, e.isDirectory() ? newest(p) : fs.statSync(p).mtimeMs);
  }
  return t;
}

exports.default = async function requireVerified() {
  const file = path.join(root, 'reports', 'verify-summary.json');
  if (!fs.existsSync(file)) throw new Error('Release gate has not run. Run "npm run verify" before packaging.');
  const s = JSON.parse(fs.readFileSync(file, 'utf8'));
  if (s.result !== 'PASS') throw new Error('Release gate failed. See reports/verify-summary.json.');
  const changed = Math.max(newest(path.join(root, 'src')), newest(path.join(root, 'test')));
  if (Date.parse(s.started) < changed) throw new Error('Source or tests changed after the last release gate run. Run "npm run verify" again.');
};
