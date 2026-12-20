// Runs the UAT suite against a Tauri test build (cargo build --features uat, UI from `node scripts/build-web.mjs --no-protect`).
// Usage: node test/uat/launch-tauri.mjs <path to textmason executable> [results.json]
//   Linux without a display: xvfb-run -a -s "-screen 0 1400x900x24" node test/uat/launch-tauri.mjs target/debug/textmason
// Prepares the fixtures and a throw-away settings folder, starts the app with TEXTMASON_UAT set (the app then runs
// test/uat/run-tauri.mjs), and exits with the app's code: 0 when every step passed. Failure screenshots go to reports/uat-shots.
// TEXTMASON_UAT_ONLY=<regex> runs only the matching steps; TEXTMASON_UAT_STEPS=<module> runs another steps module (local use).
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
const exe = process.argv[2] && path.resolve(process.argv[2]);
if (!exe || !fs.existsSync(exe)) { console.error('usage: node test/uat/launch-tauri.mjs <textmason executable> [results.json]'); process.exit(2); }
const out = path.resolve(process.argv[3] || path.join(root, 'reports', 'uat-tauri.json'));
const reports = path.dirname(out); const shots = path.join(reports, 'uat-shots');
fs.mkdirSync(reports, { recursive: true }); fs.rmSync(shots, { recursive: true, force: true }); fs.rmSync(out, { force: true });

// macOS's temp folder is a symlink (/var -> /private/var) and Windows' may be an 8.3 short name; the app and Git report
// real long paths, so the run uses those.
const tmp = fs.realpathSync.native(os.tmpdir()); // .native also expands Windows 8.3 names (RUNNER~1)
const fixture = path.join(tmp, 'textmason-fx');
execFileSync(process.execPath, [path.join(root, 'scripts', 'make-fixtures.js'), fixture], { stdio: 'inherit' });
const userData = fs.mkdtempSync(path.join(tmp, 'tm-uat-'));
const timeoutMin = Number(process.env.TEXTMASON_UAT_TIMEOUT_MIN || 40);

const env = {
  ...process.env,
  TMPDIR: tmp, TEMP: tmp, TMP: tmp,
  // Git for Windows converts line endings on checkout by default; the Git steps compare exact bytes.
  GIT_CONFIG_COUNT: '1', GIT_CONFIG_KEY_0: 'core.autocrlf', GIT_CONFIG_VALUE_0: 'false',
  TEXTMASON_UAT: path.resolve(process.env.TEXTMASON_UAT_STEPS || path.join(root, 'test', 'uat', 'uat.mjs')),
  TEXTMASON_UAT_OUT: out,
  TEXTMASON_UAT_DRIVER: path.join(root, 'test', 'uat', 'run-tauri.mjs'),
  TEXTMASON_UAT_NODE: process.execPath,
  TEXTMASON_UAT_LOG: path.join(reports, 'uat-progress.log'),
  TEXTMASON_UAT_SHOTS: shots,
  TEXTMASON_USER_DATA: userData,
  TEXTMASON_FIXTURE: fixture,
  TEXTMASON_TRUST_ANSWER: 'trust',
  // WebKitGTK under Xvfb: no GPU, so use the plain software paths
  ...(process.platform === 'linux' ? { WEBKIT_DISABLE_COMPOSITING_MODE: '1', WEBKIT_DISABLE_DMABUF_RENDERER: '1' } : {}),
};
fs.rmSync(env.TEXTMASON_UAT_LOG, { force: true });

console.log(`UAT: ${exe}\n  results ${out}\n  settings ${userData}\n  fixtures ${fixture}`);
const t0 = Date.now();
const child = spawn(exe, [], { cwd: root, env, stdio: 'inherit' });
const timer = setTimeout(() => { console.error(`UAT: no result after ${timeoutMin} minutes; stopping the app`); child.kill('SIGKILL'); }, timeoutMin * 60000);
child.on('exit', (code, signal) => {
  clearTimeout(timer);
  fs.rmSync(userData, { recursive: true, force: true });
  const secs = Math.round((Date.now() - t0) / 1000);
  if (!fs.existsSync(out)) { console.error(`UAT: the app exited (${signal || code}) after ${secs}s without writing results`); process.exit(1); }
  console.log(`UAT: app exited with ${signal || code} after ${secs}s`);
  process.exit(code === 0 ? 0 : 1);
});
