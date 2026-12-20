// Release gate: the shipped executable must not contain the UI test driver. The driver is compiled only with the
// cargo feature `uat`; this check reads the built binary and fails if any of its markers are in it.
// Usage: node scripts/no-test-hooks.mjs <executable>              (release: markers must be absent)
//        node scripts/no-test-hooks.mjs <executable> --expect-hooks (test build: proves the check can see them)
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const MARKERS = ['TEXTMASON_UAT', 'tm_uat_reply'];

export function findMarkers(bytes) {
  return MARKERS.filter((m) => bytes.includes(Buffer.from(m, 'utf8')));
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [file, flag] = process.argv.slice(2);
  if (!file) { console.error('usage: node scripts/no-test-hooks.mjs <executable> [--expect-hooks]'); process.exit(2); }
  const found = findMarkers(fs.readFileSync(file));
  if (flag === '--expect-hooks') {
    if (found.length !== MARKERS.length) { console.error(`expected the test driver in ${file}; found only: ${found.join(', ') || 'none'}`); process.exit(1); }
    console.log(`ok   test build ${file} contains the UAT driver`);
  } else {
    if (found.length) { console.error(`FAIL ${file} contains test-only code: ${found.join(', ')} (built with --features uat?)`); process.exit(1); }
    console.log(`ok   ${file} contains no test driver`);
  }
}
