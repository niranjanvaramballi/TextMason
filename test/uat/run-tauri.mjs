// Test-only UAT driver for the Tauri app. The app (built with `--features uat`) starts this script when TEXTMASON_UAT and
// TEXTMASON_UAT_OUT are set; it runs the steps module (test/uat/uat.mjs) with the same `api` the Electron driver gave it,
// writes the results to TEXTMASON_UAT_OUT and exits 0 when every step passed, 1 otherwise. The app exits with that code.
//
// Wire protocol with the app (see src-tauri/src/uat.rs): a page script goes out on stdout as one line, "\x01uat " + JSON
// string; the page answers through the tm_uat_reply command, which arrives on stdin as one JSON line { id, ok, value | error }.
// Everything else this process prints goes to stderr, so stdout carries only the protocol.
// Start it through test/uat/launch-tauri.mjs, which prepares fixtures and a throw-away settings folder.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import vm from 'node:vm';
import readline from 'node:readline';
import { execFileSync } from 'node:child_process';
import { pathToFileURL, fileURLToPath } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const PREFIX = '\u0001uat ';
const log = (...a) => process.stderr.write(a.join(' ') + '\n');

const pending = new Map(); let nextId = 1;
const listen = () => readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let r; try { r = JSON.parse(line); } catch { return; }
  const p = pending.get(r.id); if (!p) return;
  pending.delete(r.id); clearTimeout(p.timer);
  if (r.ok) p.resolve(r.value); else p.reject(new Error(r.error || 'page script failed'));
}).on('close', () => { log('UAT driver: the app closed the connection'); process.exit(3); });

const compiles = (code) => { try { new vm.Script(code); return true; } catch { return false; } };
/** Electron's executeJavaScript returns the value of the script's last statement; build a function body that returns it. */
export function toFunctionBody(src) {
  const s = src.trim().replace(/;+\s*$/, '');
  if (compiles(`(async () => { return (${s}\n); })`)) return `return (${s}\n);`;
  for (let i = s.lastIndexOf(';'); i > 0; i = s.lastIndexOf(';', i - 1)) {
    const head = s.slice(0, i + 1); const last = s.slice(i + 1).trim();
    if (last && compiles(`(async () => { ${head}\nreturn (${last}\n); })`)) return `${head}\nreturn (${last}\n);`;
  }
  return `${s};\nreturn undefined;`;
}

/** Runs JavaScript in the page and resolves with its (JSON) value; rejects on an exception or after `ms`. */
function exec(src, ms = 120000) {
  const id = nextId++;
  const script = `(async () => { let r; try { const v = await (async () => { ${toFunctionBody(src)} })(); r = { id: ${id}, ok: true, value: v === undefined ? null : JSON.parse(JSON.stringify(v)) }; }
    catch (e) { r = { id: ${id}, ok: false, error: String(e) + (e && e.stack ? ' | ' + String(e.stack).split('\\n').slice(0, 4).join(' / ') : '') }; }
    window.__TAURI__.core.invoke('tm_uat_reply', { reply: r }).catch((e) => console.warn('uat reply', e)); })();`;
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`page script timed out after ${ms} ms: ${src.slice(0, 120)}`)); }, ms);
    pending.set(id, { resolve, reject, timer });
    process.stdout.write(PREFIX + JSON.stringify(script) + '\n');
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function waitFor(what, js, ms) {
  const t0 = Date.now(); let last;
  while (Date.now() - t0 < ms) { last = await exec(js, 5000).catch((e) => e.message); if (last === true) return; await sleep(100); }
  throw new Error(`timed out waiting for ${what} (last answer: ${String(last).slice(0, 300)})`);
}

/** A picture of the whole screen with the system's own tool (best effort: a missing tool only loses the picture). */
function screenshot(file) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  try {
    if (process.platform === 'darwin') execFileSync('screencapture', ['-x', file], { stdio: 'ignore', timeout: 15000 });
    else if (process.platform === 'win32') {
      const ps = 'Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; '
        + '$g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen($b.Left,$b.Top,0,0,$i.Size); $i.Save($env:TM_SHOT)';
      execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', ps], { stdio: 'ignore', timeout: 30000, env: { ...process.env, TM_SHOT: file } });
    } else execFileSync('import', ['-window', 'root', file], { stdio: 'ignore', timeout: 15000 });
    return true;
  } catch (e) { log(`screenshot failed (${file}): ${e.message}`); return false; }
}

/** The steps name PC keys; on a Mac, Cmd+Home/End (start/end of document) is Cmd+Up/Down, as a Mac user would press. */
export function macKey(keyCode, mods, platform = process.platform) {
  if (platform !== 'darwin' || !mods.includes('cmd')) return keyCode;
  return { Home: 'Up', End: 'Down' }[keyCode] || keyCode;
}

const shots = process.env.TEXTMASON_UAT_SHOTS; let failures = 0;
const api = {
  host: 'tauri', sleep, exec,
  key: async (keyCode, mods = [], wait = 60) => { const k = macKey(keyCode, mods); await exec(`window.__uat.key(${JSON.stringify(k)}, ${JSON.stringify(mods)})`); await sleep(wait); },
  // Into editors and inputs a line goes in one page call, so it lands faster than Monaco's suggestion debounce as it did with
  // Electron's queued input. Into the terminal every key becomes its own pty:write call, and Tauri does not keep separate
  // calls in order, so there it is one character per round trip, at human speed.
  type: async (text) => {
    const terminal = await exec('!!document.activeElement?.classList.contains("xterm-helper-textarea")');
    // In editors the Enter goes in the same call too, so no word suggestion can pop up and be accepted between lines.
    if (!terminal) await exec(`window.__uat.type(${JSON.stringify(text)})`);
    else for (const part of text.split(/(\n)/)) {
      if (part === '\n') await api.key('Enter');
      else for (const ch of part) { await exec(`window.__uat.type(${JSON.stringify(ch)})`); await sleep(8); }
    }
    await sleep(60);
  },
  move: async (x, y, mods = []) => { await exec(`window.__uat.mouse('move', ${Math.round(x)}, ${Math.round(y)}, ${JSON.stringify(mods)})`); await sleep(40); },
  click: async (x, y, mods = [], clickCount = 1) => { await exec(`window.__uat.mouse('click', ${Math.round(x)}, ${Math.round(y)}, ${JSON.stringify(mods)}, ${clickCount})`); await sleep(120); },
  screenshot,
  onFail: async (name) => {
    if (shots && failures++ < 40) screenshot(path.join(shots, `${String(failures).padStart(2, '0')}-${name.replace(/[^\w.-]+/g, '_').slice(0, 80)}.png`));
    // What the screen said, for CI logs (artifacts may not be at hand): terminal tail, active panel, toasts, focus.
    const seen = await exec(`({ terminal: [...document.querySelectorAll('.xterm-view.active .xterm-rows > div')].map((d) => d.textContent.trimEnd()).filter(Boolean).join(' / ').slice(-900),
      panel: (document.querySelector('#panel-body .pview.active')?.innerText || '').slice(-500), toasts: [...document.querySelectorAll('.toast')].map((t) => t.innerText).join(' | ').slice(-400),
      focus: (document.activeElement?.className || document.activeElement?.tagName || '') + '' })`, 10000).catch((e) => e.message);
    log(`  [${name}] screen: ${JSON.stringify(seen)}`);
  },
};

/** Synthetic input carries no user activation, so WebKit refuses the clipboard write Monaco makes for the Linux primary
 * selection after a click. A real click is allowed to; this one message is not counted as a page error. */
export const SYNTHETIC_INPUT_ARTIFACT = /The request is not allowed by the user agent or the platform in the current context/;
const real = (e) => String(e).split(' || ').some((part) => !SYNTHETIC_INPUT_ARTIFACT.test(part));

/** Every recorded step passed or was skipped on purpose, and the page logged no errors. */
export function verdict(results) {
  const meta = ['consoleErrors', 'errorSteps', 'fatal'];
  const steps = Object.entries(results).filter(([k]) => !meta.includes(k));
  const failed = steps.filter(([, v]) => v !== 'PASS' && !String(v).startsWith('SKIP'));
  const all = [...(results.consoleErrors || []), ...(results.errorSteps || [])];
  const errors = all.filter(real);
  return { total: steps.length, skipped: steps.filter(([, v]) => String(v).startsWith('SKIP')).length, failed, errors, ignored: all.length - errors.length, ok: !results.fatal && steps.length > 0 && !failed.length && !errors.length };
}

async function main() {
  console.log = (...a) => log(...a); // stdout is the protocol channel
  const out = process.env.TEXTMASON_UAT_OUT; const steps = process.env.TEXTMASON_UAT;
  let results;
  listen();
  try {
    await waitFor('the page', 'document.readyState === "complete" && !!window.textmason && !!window.__TAURI__', 60000);
    await exec(fs.readFileSync(path.join(HERE, 'tauri-input.js'), 'utf8'));
    await exec(`window.__fixture = ${JSON.stringify(process.env.TEXTMASON_FIXTURE || path.join(os.tmpdir(), 'textmason-fx'))}; true`);
    await waitFor('the workbench', `(async () => { const a = await import('/app.mjs'); const { keybindings } = await import('/commands.mjs');
      return a.wb.groups.length > 0 && keybindings.map.size > 0 && typeof monaco === 'object'; })()`, 60000);
    // The steps compare text with "\n"; new documents on Windows default to CRLF, so the run fixes the setting to LF.
    // (Files keep their own line endings: the CRLF journey UAT-J2 still saves CRLF.)
    await exec(`(async () => { const { saveSettings } = await import('/features/settings.mjs'); await saveSettings({ 'files.eol': 'LF' }); return true; })()`);
    const mod = await import(pathToFileURL(path.resolve(steps)).href);
    results = await mod.default(api);
  } catch (e) { results = { fatal: String((e && e.stack) || e) }; }
  fs.mkdirSync(path.dirname(path.resolve(out)), { recursive: true });
  fs.writeFileSync(out, JSON.stringify(results, null, 2));
  const v = verdict(results);
  if (!v.ok && shots && !failures) screenshot(path.join(shots, 'final.png'));
  log(`UAT (Tauri): ${v.total - v.failed.length - v.skipped}/${v.total} passed, ${v.skipped} skipped, ${v.errors.length} page error(s), ${v.ignored} synthetic-input clipboard refusal(s) ignored${results.fatal ? ', FATAL ' + results.fatal : ''}`);
  for (const [k, val] of v.failed) log(`  FAIL ${k}: ${String(val).slice(0, 300)}`);
  for (const e of v.errors) log(`  error: ${String(e).slice(0, 300)}`);
  process.exit(v.ok ? 0 : 1);
}

if (process.env.TEXTMASON_UAT && process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
