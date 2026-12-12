// Fails when any installer under the given folder is 50 MB or larger (the project's size limit).
import { readdirSync, statSync } from 'node:fs';
import { join, extname } from 'node:path';

const LIMIT = 50 * 1024 * 1024;
const KINDS = new Set(['.exe', '.msi', '.dmg', '.appimage', '.deb', '.rpm']);

function* walk(dir) {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) yield* walk(p); else yield p;
  }
}

const root = process.argv[2];
if (!root) { console.error('usage: node scripts/size-check.mjs <bundle-folder>'); process.exit(2); }
let found = 0, bad = 0;
for (const f of walk(root)) {
  if (!KINDS.has(extname(f).toLowerCase())) continue;
  found++;
  const size = statSync(f).size;
  const ok = size < LIMIT;
  if (!ok) bad++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${(size / 1048576).toFixed(1).padStart(6)} MB  ${f}`);
}
if (!found) { console.error('no installers found'); process.exit(1); }
process.exit(bad ? 1 : 0);
