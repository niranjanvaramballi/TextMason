// Converts V8 precise coverage (captured during the smoke + UAT run with TEXTMASON_COVERAGE) into
// line / function / block(branch) percentages per renderer file.
import fs from 'node:fs';
const input = process.argv[2] || 'reports/renderer-coverage.json';
const data = JSON.parse(fs.readFileSync(input, 'utf8'));
const rows = []; let T = { l: 0, lc: 0, f: 0, fc: 0, b: 0, bc: 0 };
for (const script of data) {
  const rel = new URL(script.url).pathname; if (!rel.endsWith('.mjs') && !rel.endsWith('.js')) continue;
  const file = rel.startsWith('/core/') ? 'src' + rel : 'src/renderer' + rel;
  if (!fs.existsSync(file)) continue;
  const src = fs.readFileSync(file, 'utf8');
  const counts = new Int32Array(src.length).fill(-1);
  const ranges = script.functions.flatMap((fn) => fn.ranges).sort((a, b) => (a.startOffset - b.startOffset) || (b.endOffset - a.endOffset));
  for (const r of ranges) for (let i = r.startOffset; i < Math.min(r.endOffset, src.length); i++) counts[i] = r.count; // inner ranges overwrite outer
  let l = 0, lc = 0, off = 0; const missed = [];
  src.split('\n').forEach((line, n) => {
    const t = line.trim(); const first = line.search(/\S/);
    if (t && !t.startsWith('//') && !t.startsWith('*') && !t.startsWith('/*') && !/^[})\];,]+$/.test(t) && !/^import\s/.test(t)) { l++; if (counts[off + first] > 0) lc++; else missed.push(n + 1); }
    off += line.length + 1;
  });
  const fns = script.functions.filter((fn) => fn.functionName || fn.ranges[0].startOffset > 0);
  const f = fns.length, fc = fns.filter((fn) => fn.ranges[0].count > 0).length;
  const blocks = script.functions.flatMap((fn) => (fn.isBlockCoverage ? fn.ranges.slice(1) : []));
  const b = blocks.length, bc = blocks.filter((r) => r.count > 0).length;
  rows.push({ file, l, lc, f, fc, b, bc, missed });
  T.l += l; T.lc += lc; T.f += f; T.fc += fc; T.b += b; T.bc += bc;
}
const pct = (a, b) => (b ? (100 * a / b).toFixed(2) : '100.00');
console.log('file'.padEnd(46), 'lines %'.padStart(8), 'funcs %'.padStart(8), 'blocks %'.padStart(9));
for (const r of rows.sort((a, b) => a.file.localeCompare(b.file))) console.log(r.file.padEnd(46), pct(r.lc, r.l).padStart(8), pct(r.fc, r.f).padStart(8), pct(r.bc, r.b).padStart(9));
console.log('ALL'.padEnd(46), pct(T.lc, T.l).padStart(8), pct(T.fc, T.f).padStart(8), pct(T.bc, T.b).padStart(9));
if (process.argv.includes('--missed')) for (const r of rows) if (r.missed.length) console.log(r.file, r.missed.slice(0, 60).join(','));
