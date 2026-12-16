// Release code protection: produces build/protected/src — an obfuscated, minified copy of TextMason's own code
// with all test hooks removed. electron-builder packages this copy (see electron-builder.yml `files`).
// Usage: node scripts/protect.mjs            → release build (test hooks stripped)
//        node scripts/protect.mjs --test     → same obfuscation, test hooks kept (to run the test suites on protected code)
// Third-party code (Monaco, iconv-lite) is not modified; its license notices ship unchanged.
import fs from 'node:fs';
import path from 'node:path';
import JavaScriptObfuscator from 'javascript-obfuscator';

const TEST = process.argv.includes('--test');
const SRC = 'src'; const OUT = path.join('build', 'protected', 'src');
fs.rmSync(path.join('build', 'protected'), { recursive: true, force: true });

/** Remove `// @test-hooks:start … // @test-hooks:end` regions (keeping an optional `// @prod-replacement:` line). */
export function stripTestHooks(code) {
  return code.replace(/^[ \t]*\/\/ @test-hooks:start\r?\n([\s\S]*?)^[ \t]*\/\/ @test-hooks:end\r?\n/gm, (m, body) => {
    const r = body.match(/\/\/ @prod-replacement: (.*?)\r?\n/); return r ? r[1] + '\n' : '';
  });
}

// Options balance protection with editor responsiveness: identifiers renamed, strings moved to an encoded
// array, light control-flow flattening, no comments/whitespace. Exported names and global `monaco` are preserved.
const base = {
  compact: true, simplify: true, identifierNamesGenerator: 'hexadecimal', renameGlobals: false,
  stringArray: true, stringArrayEncoding: ['base64'], stringArrayThreshold: 0.75, stringArrayRotate: true, stringArrayShuffle: true,
  stringArrayWrappersCount: 1, stringArrayWrappersType: 'function', splitStrings: false,
  controlFlowFlattening: true, controlFlowFlatteningThreshold: 0.2, deadCodeInjection: false,
  numbersToExpressions: false, transformObjectKeys: false, unicodeEscapeSequence: false,
  selfDefending: false, debugProtection: false, disableConsoleOutput: false, sourceMap: false,
  reservedNames: ['^monaco$', '^require$', '^define$'], reservedStrings: ['^vs/', '^/', '^textmason'],
};
// Hot paths (typing, tokenising, large searches) get lighter settings to keep them fast.
const LIGHT = /(textTools|encoding|javaSymbols|engine|globs|md5|keyboard|statusbar)\.mjs$/;

let files = 0, inBytes = 0, outBytes = 0;
for (const file of walk(SRC)) {
  const rel = path.relative(SRC, file); const dest = path.join(OUT, rel);
  fs.mkdirSync(path.dirname(dest), { recursive: true });
  if (!/\.(mjs|cjs|js)$/.test(file)) { fs.copyFileSync(file, dest); continue; }
  let code = fs.readFileSync(file, 'utf8'); inBytes += code.length;
  if (!TEST) code = stripTestHooks(code);
  const opts = { ...base, ...(LIGHT.test(file) ? { controlFlowFlattening: false, stringArrayThreshold: 0.5 } : {}), target: file.includes('/renderer/') ? 'browser-no-eval' : 'node', sourceType: file.endsWith('.cjs') || file.endsWith('boot.js') ? 'script' : 'module' };
  const out = JavaScriptObfuscator.obfuscate(code, opts).getObfuscatedCode();
  fs.writeFileSync(dest, out); outBytes += out.length; files++;
}
if (!TEST) { // guard: nothing test-only may survive into a release build
  for (const f of walk(OUT)) { const c = fs.readFileSync(f, 'utf8'); if (/TEXTMASON_(SMOKE|UAT|COVERAGE|USER_DATA|CONSOLE|HEADLESS)/.test(c)) { console.error('Test hook left in', f); process.exit(1); } }
}
console.log(`protected ${files} files (${(inBytes / 1024).toFixed(0)} KB → ${(outBytes / 1024).toFixed(0)} KB)${TEST ? ' [test hooks kept]' : ' [release: test hooks stripped]'} → ${OUT}`);

function* walk(dir) { for (const e of fs.readdirSync(dir, { withFileTypes: true })) { const p = path.join(dir, e.name); if (e.isDirectory()) yield* walk(p); else yield p; } }
