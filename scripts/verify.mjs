// Release gate: unit (JUnit report), integration, coverage >= 95%, regression smoke and UAT must all pass.
// Every dist:* script runs this first; a failure stops packaging. Reports go to reports/.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const root = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1')), '..');
const reports = path.join(root, 'reports'); fs.mkdirSync(reports, { recursive: true });
const fixture = path.join(os.tmpdir(), 'textmason-fx');
const electron = path.join(root, 'node_modules', 'electron', 'dist', process.platform === 'win32' ? 'electron.exe' : process.platform === 'darwin' ? 'Electron.app/Contents/MacOS/Electron' : 'electron');
const needsXvfb = process.platform === 'linux' && !process.env.DISPLAY;
const summary = { started: new Date().toISOString(), stages: [] };

function run(name, cmd, args, env = {}) {
  const t0 = Date.now(); console.log(`\n== ${name}`);
  const r = spawnSync(cmd, args, { cwd: root, stdio: 'inherit', env: { ...process.env, ...env }, timeout: 15 * 60 * 1000 });
  return { name, ok: r.status === 0, seconds: Math.round((Date.now() - t0) / 1000), detail: r.error ? r.error.message : `exit ${r.status}` };
}
function app(name, env, out) {
  fs.rmSync(out, { force: true });
  const userData = fs.mkdtempSync(path.join(os.tmpdir(), 'es-verify-'));
  const args = ['--no-sandbox', '.']; const cmd = needsXvfb ? 'xvfb-run' : electron;
  const r = run(name, cmd, needsXvfb ? ['-a', '-s', '-screen 0 1400x900x24', electron, ...args] : args, { TEXTMASON_USER_DATA: userData, TEXTMASON_FIXTURE: fixture, TEXTMASON_SMOKE_OUT: out, TEXTMASON_SMOKE_DELAY: '2500', TEXTMASON_TRUST_ANSWER: 'trust', ...env });
  fs.rmSync(userData, { recursive: true, force: true });
  if (!fs.existsSync(out)) return { ...r, ok: false, detail: 'no result file' };
  const res = JSON.parse(fs.readFileSync(out, 'utf8'));
  const failed = Object.entries(res).filter(([k, v]) => !['consoleErrors', 'errorSteps'].includes(k) && v !== 'PASS').map(([k, v]) => `${k}: ${JSON.stringify(v).slice(0, 300)}`);
  const errors = [...(res.consoleErrors || []), ...(res.errorSteps || [])];
  const total = Object.keys(res).filter((k) => !['consoleErrors', 'errorSteps'].includes(k)).length;
  return { ...r, ok: r.ok !== false && !failed.length && !errors.length, detail: `${total - failed.length}/${total} passed, ${errors.length} console error(s)`, failed, errors: errors.map((e) => String(e).slice(0, 300)) };
}

const stages = [
  () => run('Unit + integration tests with 95% coverage gate (JUnit XML)', process.execPath, ['--test', '--experimental-test-coverage', '--test-coverage-include=src/**',
    '--test-coverage-lines=95', '--test-coverage-branches=95', '--test-coverage-functions=95',
    '--test-reporter=junit', `--test-reporter-destination=${path.join(reports, 'junit.xml')}`, '--test-reporter=lcov', `--test-reporter-destination=${path.join(reports, 'lcov.info')}`,
    '--test-reporter=dot', '--test-reporter-destination=stdout', ...fs.readdirSync(path.join(root, 'test')).filter((f) => f.endsWith('.test.mjs')).map((f) => `test/${f}`),
    ...fs.readdirSync(path.join(root, 'test', 'integration')).filter((f) => f.endsWith('.test.mjs')).map((f) => `test/integration/${f}`)]),
  () => run('Fixtures', process.execPath, ['scripts/make-fixtures.js', fixture]),
  () => app('Regression smoke suite', { TEXTMASON_HEADLESS: '1', TEXTMASON_SMOKE: 'test/e2e/smoke.js' }, path.join(reports, 'smoke.json')),
  () => app('UAT suite (real keyboard and mouse input)', { TEXTMASON_UAT: 'test/uat/uat.mjs', TEXTMASON_UAT_LOG: path.join(reports, 'uat-progress.log') }, path.join(reports, 'uat.json')),
];

let ok = true;
for (const s of stages) {
  const r = s(); summary.stages.push(r);
  console.log(`-- ${r.ok ? 'PASS' : 'FAIL'} ${r.name} (${r.detail}, ${r.seconds}s)`); for (const f of r.failed || []) console.log('   ' + f); for (const e of r.errors || []) console.log('   error: ' + e);
  if (!r.ok) { ok = false; break; }
}
summary.finished = new Date().toISOString(); summary.result = ok ? 'PASS' : 'FAIL';
fs.writeFileSync(path.join(reports, 'verify-summary.json'), JSON.stringify(summary, null, 2));
console.log(`\nRelease gate: ${summary.result}. Report: reports/verify-summary.json`);
process.exit(ok ? 0 : 1);
