// Screenshots for README and docs: builds a small demo project, drives the app through the main features and
// captures each one. Not part of the release gate.
// Run: TEXTMASON_UAT=test/screens/shoot.mjs TEXTMASON_SHOTS=/tmp/shots TEXTMASON_TRUST_ANSWER=trust \
//      TEXTMASON_USER_DATA=/tmp/ud-shots TEXTMASON_SMOKE_OUT=/tmp/shots.json xvfb-run -s "-screen 0 1440x960x24" electron .
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const OUT = process.env.TEXTMASON_SHOTS || '/tmp/shots';
const BASE = '/tmp/tm-demo';
const J = JSON.stringify;

function demoProject() {
  fs.rmSync(BASE, { recursive: true, force: true });
  const root = path.join(BASE, 'ledger-app'); const w = (rel, text) => { const f = path.join(root, rel); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); };
  const env = { ...process.env, GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_NAME: 'Niranjan', GIT_AUTHOR_EMAIL: 'dev@example.com', GIT_COMMITTER_NAME: 'Niranjan', GIT_COMMITTER_EMAIL: 'dev@example.com' };
  const g = (...a) => execFileSync('git', a, { cwd: root, stdio: 'pipe', env }).toString();
  fs.mkdirSync(root, { recursive: true });
  g('init', '-q', '-b', 'main');
  w('package.json', JSON.stringify({ name: 'ledger-app', version: '1.2.0', private: true, scripts: { build: 'tsc' } }, null, 2) + '\n');
  w('tsconfig.json', JSON.stringify({ compilerOptions: { target: 'es2022', module: 'es2022', strict: true, noEmit: true }, include: ['src'] }, null, 2) + '\n');
  w('src/ledger.ts', `export interface Entry {
  id: string;
  account: string;
  amount: number;
  postedAt: Date;
}

export class Ledger {
  private entries: Entry[] = [];

  post(entry: Entry): void {
    if (!Number.isFinite(entry.amount)) throw new Error('Amount must be a number');
    this.entries.push(entry);
  }

  balance(account: string): number {
    return this.entries
      .filter((e) => e.account === account)
      .reduce((sum, e) => sum + e.amount, 0);
  }

  history(account: string): Entry[] {
    return this.entries.filter((e) => e.account === account).sort((a, b) => +a.postedAt - +b.postedAt);
  }
}
`);
  w('README.md', '# Ledger App\n\nA small double-entry ledger used to demo TextMason.\n\n## Features\n\n- Post entries to accounts\n- Running balance per account\n- Monthly statements\n');
  g('add', '.'); g('commit', '-qm', 'Initial ledger model');
  w('src/report.py', `from dataclasses import dataclass


@dataclass
class Line:
    account: str
    amount: float


def statement(lines, account):
    total = 0.0
    rows = []
    for line in lines:
        if line.account == account:
            total += line.amount
            rows.append((line.amount, total))
    return rows, total


if __name__ == "__main__":
    data = [Line("cash", 120.0), Line("rent", -900.0), Line("cash", 45.5), Line("cash", -20.0)]
    rows, total = statement(data, "cash")
    print("closing balance", total)
`);
  g('add', '.'); g('commit', '-qm', 'Add statement report');
  g('checkout', '-q', '-b', 'feature/csv-import');
  w('src/importer.ts', `import { Entry } from './ledger';

export function parseCsv(text: string): Entry[] {
  return text.trim().split('\\n').slice(1).map((row, i) => {
    const [account, amount, date] = row.split(',');
    return { id: String(i + 1), account, amount: Number(amount), postedAt: new Date(date) };
  });
}
`);
  w('data/transactions.csv', 'account,amount,date\ncash,120.00,2026-01-03\nrent,-900.00,2026-01-05\ncash,45.50,2026-01-09\nfees,-12.75,2026-01-12\ncash,-20.00,2026-01-15\nsales,310.00,2026-01-18\ncash,88.20,2026-01-21\nfees,-4.10,2026-01-24\n');
  g('add', '.'); g('commit', '-qm', 'CSV importer');
  w('src/importer.ts', fs.readFileSync(path.join(root, 'src/importer.ts'), 'utf8').replace('export function', '/** Parses account,amount,date rows. */\nexport function'));
  g('commit', '-qam', 'Document the importer');
  g('checkout', '-q', 'main');
  w('README.md', fs.readFileSync(path.join(root, 'README.md'), 'utf8') + '- Export to CSV\n');
  g('commit', '-qam', 'Mention CSV export');
  g('merge', '-q', '--no-ff', '-m', "Merge branch 'feature/csv-import'", 'feature/csv-import');
  w('src/ledger.ts', fs.readFileSync(path.join(root, 'src/ledger.ts'), 'utf8').replace("    this.entries.push(entry);", "    if (this.entries.some((e) => e.id === entry.id)) throw new Error(`Duplicate entry ${entry.id}`);\n    this.entries.push(entry);"));
  g('commit', '-qam', 'Reject duplicate entries');
  g('tag', 'v1.2.0');
  // a binary file for the hex view
  fs.writeFileSync(path.join(root, 'data', 'logo.bin'), Buffer.from(Array.from({ length: 640 }, (_, i) => (i * 37 + (i >> 3)) & 255)));
  // a second repository with a merge conflict
  const c = path.join(BASE, 'conflict-demo'); fs.mkdirSync(c);
  const gc = (...a) => execFileSync('git', a, { cwd: c, stdio: 'pipe', env }).toString();
  gc('init', '-q', '-b', 'main');
  fs.writeFileSync(path.join(c, 'rates.ts'), "export const rates = {\n  fx: 'daily',\n  fee: 0.015,\n  rounding: 'half-even',\n};\n"); gc('add', '.'); gc('commit', '-qm', 'rates');
  gc('checkout', '-q', '-b', 'pricing'); fs.writeFileSync(path.join(c, 'rates.ts'), "export const rates = {\n  fx: 'daily',\n  fee: 0.0125, // new tier\n  rounding: 'half-even',\n};\n"); gc('commit', '-qam', 'Lower fee');
  gc('checkout', '-q', 'main'); fs.writeFileSync(path.join(c, 'rates.ts'), "export const rates = {\n  fx: 'hourly',\n  fee: 0.02,\n  rounding: 'half-even',\n};\n"); gc('commit', '-qam', 'Hourly FX');
  try { gc('merge', 'pricing'); } catch { /* conflict expected */ }
  return { root, conflict: c };
}

export default async function shoot(api) {
  const { key, type, sleep } = api; const done = {};
  fs.mkdirSync(OUT, { recursive: true });
  const R = (body) => api.exec(`(async () => { const a = await import('/app.mjs'); const wb = a.wb; const { state } = await import('/state.mjs'); const { registry } = await import('/commands.mjs'); ${body} })()`);
  const until = async (js, ms = 8000) => { const t0 = Date.now(); while (Date.now() - t0 < ms) { if (await R(js).catch(() => false)) return true; await sleep(150); } return false; };
  const shot = async (name, fn) => { try { await fn(); await sleep(500); await api.screenshot(path.join(OUT, name + '.png')); done[name] = 'ok'; } catch (e) { done[name] = 'ERROR ' + String(e.stack || e).slice(0, 300); } };
  const esc = async () => { await key('Escape'); await sleep(150); };
  const closePanel = () => R(`if (!document.body.classList.contains('no-panel')) await registry.run('view.togglePanel'); return true`).catch(() => {});
  const reset = async () => { await R(`try { await registry.run('view.unsplit'); } catch {} return true`).catch(() => {}); await closePanel(); };

  const { root, conflict } = demoProject();
  const F = (rel) => J(path.join(root, rel));
  await R(`const { saveSettings } = await import('/features/settings.mjs'); await saveSettings({ 'workbench.theme': 'textmason-dark', 'editor.fontSize': 14, 'editor.minimap.enabled': true }); return true`).catch(() => {});
  await R(`await a.openFolder(${J(root)}); return true`); await sleep(1200);

  await shot('01-editor-overview', async () => {
    await R(`await a.revealView('explorer'); await wb.openAndShow(${F('src/ledger.ts')}); return true`);
    await R(`const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 17, column: 5 }); ed.focus(); return true`); await sleep(1500);
  });

  await shot('02-command-palette', async () => {
    await R('wb.activeEditor().focus(); return true');
    await key('P', ['control', 'shift']); await sleep(300); await type('git: '); await sleep(600);
  });
  await esc();

  await shot('03-language-intelligence', async () => {
    await until(`return monaco.editor.getModelMarkers({}).length >= 0 && !!document.querySelector('.statusbar, #statusbar')`, 2000);
    await R(`const ed = wb.activeEditor(); const m = ed.getModel(); const line = m.getLineCount();
      ed.executeEdits('shot', [{ range: new monaco.Range(line, 1, line, 1), text: '\\nconst books = new Ledger();\\nbooks.' }]); ed.setPosition({ lineNumber: line + 2, column: 7 }); ed.focus(); return true`);
    await sleep(4000); // language server start-up
    await R(`wb.activeEditor().trigger('shot', 'editor.action.triggerSuggest', {}); return true`);
    await until(`return !!document.querySelector('.suggest-widget.visible .monaco-list-row')`, 15000);
    await sleep(800);
  });
  await esc();
  await R(`const ed = wb.activeEditor(); while (ed.getModel().canUndo?.() ?? false) { ed.trigger('shot', 'undo'); if (!ed.getModel().getValue().includes('books.')) break; } return true`).catch(() => {});

  await shot('04-integrated-terminal', async () => {
    await R(`await registry.run('terminal.new', { cwd: ${J(root)} }); return true`);
    await until(`return (document.querySelector('.xterm-rows')?.innerText || '').trim().length > 0`, 10000);
    await R(`document.querySelector('.xterm-helper-textarea')?.focus(); return true`);
    await sleep(2000); await type("PS1='ledger-app $ '; clear\n"); await sleep(1000);
    await type('git log --oneline --graph --decorate -8\n'); await sleep(1500);
  });

  await shot('05-source-control', async () => {
    fs.writeFileSync(path.join(root, 'src/ledger.ts'), fs.readFileSync(path.join(root, 'src/ledger.ts'), 'utf8').replace('  history(account: string): Entry[] {', '  accounts(): string[] {\n    return [...new Set(this.entries.map((e) => e.account))].sort();\n  }\n\n  history(account: string): Entry[] {'));
    fs.writeFileSync(path.join(root, 'CHANGELOG.md'), '# Changelog\n\n## 1.3.0\n- List accounts\n');
    await R(`await registry.run('terminal.toggle'); const Git = await import('/features/git.mjs'); await Git.refreshGit(); await a.revealView('git'); return true`);
    await sleep(800);
    await R(`const box = document.querySelector('#sidebar-body .git-msg'); box.focus(); return true`); await type('List accounts in the ledger');
    await R(`await registry.run('git.compareWithHead', { file: ${F('src/ledger.ts')} }); return true`); await sleep(1500);
  });

  await shot('06-git-history-graph', async () => { await R(`await registry.run('git.showGraph'); return true`); await sleep(1800); });

  await shot('07-find-in-files', async () => {
    await R(`await registry.run('search.findInFiles'); return true`); await sleep(300);
    await R(`const f = document.getElementById('search-find'); f.focus(); f.select(); return true`); await type('account'); await key('Enter'); await sleep(2000);
  });

  await shot('08-debugger', async () => {
    const py = path.join(root, 'src/report.py');
    await R(`await a.revealView('debug'); await wb.openAndShow(${J(py)}); const dbg = await import('/features/debug.mjs');
      await dbg.createLaunchConfiguration({ name: 'Python: report', type: 'python', request: 'launch', program: '\${file}', cwd: '\${fileDirname}', console: 'internalConsole' });
      await wb.openAndShow(${J(py)}); const ed = wb.activeEditor(); ed.setPosition({ lineNumber: 16, column: 1 }); ed.focus(); await registry.run('debug.toggleBreakpoint'); return true`);
    await key('F5');
    await until(`const dbg = await import('/features/debug.mjs'); return dbg.debugState.frame?.line === 16`, 40000);
    await R(`await a.revealView('debug'); return true`); await sleep(1500);
    await key('F5'); await until(`const dbg = await import('/features/debug.mjs'); return dbg.debugState.frame?.line === 16`, 10000); await sleep(1500);
  });
  await R(`try { await registry.run('debug.stop'); } catch {} return true`); await sleep(1500); await closePanel();

  await shot('09-merge-conflict', async () => {
    await R(`await a.openFolder(${J(conflict)}); const Git = await import('/features/git.mjs'); await Git.refreshGit(); await a.revealView('git');
      await registry.run('git.resolveConflict', { file: ${J(path.join(conflict, 'rates.ts'))} }); return true`); await sleep(1800);
  });

  await shot('10-spell-check', async () => {
    await R(`await a.openFolder(${J(root)}); return true`); await sleep(800);
    fs.writeFileSync(path.join(root, 'NOTES.md'), '# Release notes\n\nCustomers can now recieve a monthly statment for every account.\nThe importer skips rows with an invalid ammount.\n');
    await R(`await wb.openAndShow(${F('NOTES.md')}); return true`);
    await until(`return monaco.editor.getModelMarkers({ owner: 'textmason-spell' }).length >= 3`, 10000);
    await R(`const ed = wb.activeEditor(); const m = ed.getModel(); const off = m.getValue().indexOf('recieve') + 2; ed.setPosition(m.getPositionAt(off)); ed.focus(); return true`); await sleep(400);
    await R(`wb.activeEditor().trigger('shot', 'editor.action.quickFix', {}); return true`); await sleep(1500);
  });
  await esc();

  await shot('11-markdown-preview', async () => { await R(`await wb.openAndShow(${F('README.md')}); await registry.run('view.preview'); return true`); await sleep(1800); });
  await reset();

  await shot('12-compare-side-by-side', async () => {
    const before = path.join(BASE, 'rates-before.ts'); const after = path.join(BASE, 'rates-after.ts');
    fs.writeFileSync(before, "export const rates = {\n  fx: 'daily',\n  fee: 0.015,\n  rounding: 'half-even',\n  currencies: ['USD', 'EUR'],\n};\n");
    fs.writeFileSync(after, "export const rates = {\n  fx: 'hourly',\n  fee: 0.0125,\n  rounding: 'half-even',\n  currencies: ['USD', 'EUR', 'INR'],\n  minimum: 1,\n};\n");
    await R(`await wb.openAndShow(${J(before)}); await wb.openAndShow(${J(after)}); await registry.run('compare.two', { left: ${J(before)}, right: ${J(after)} }); return true`); await sleep(1500);
  });

  await shot('13-light-theme-column-select', async () => {
    await closePanel();
    await R(`const { saveSettings } = await import('/features/settings.mjs'); await saveSettings({ 'workbench.theme': 'textmason-light' });
      await a.revealView('explorer'); await wb.openAndShow(${F('data/transactions.csv')}); const ed = wb.activeEditor();
      ed.setSelections([2, 3, 4, 5, 6, 7, 8, 9].map((l) => new monaco.Selection(l, ed.getModel().getLineContent(l).indexOf(',') + 2, l, ed.getModel().getLineContent(l).lastIndexOf(',') + 1))); ed.focus(); return true`); await sleep(1000);
    await api.move(700, 300); await sleep(2500); await api.move(720, 320); await sleep(500);
    done.themeDuringShot13 = await R('return document.body.className + " / " + getComputedStyle(document.body).backgroundColor');
  });

  await shot('14-hex-view', async () => { await R(`await wb.openAndShow(${F('data/logo.bin')}); return true`); await sleep(1500); });

  await shot('15-extensions', async () => {
    await R(`const { saveSettings } = await import('/features/settings.mjs'); await saveSettings({ 'workbench.theme': 'textmason-dark' }); return true`);
    const samples = path.resolve('docs/examples/extensions');
    fs.mkdirSync(path.join(root, 'config'), { recursive: true });
    fs.writeFileSync(path.join(root, 'config/app.toml'), '# Ledger service settings\n[server]\nhost = "127.0.0.1"\nport = 8080\n\n[ledger]\ncurrency = "USD"\nrounding = "half-even"\nclose_day = 28\nreports = ["daily", "monthly"]\n');
    for (const [dir] of [['toml-language'], ['word-count-plus']]) {
      await R(`window.__extInstall = registry.run('extensions.installFromFolder', ${J(path.join(samples, dir))}); return true`);
      if (await until('return !!document.querySelector(".ext-confirm")')) await R('document.querySelector(".ext-confirm .btn.primary").click(); await window.__extInstall; return true');
      await sleep(800);
    }
    await R(`await a.revealView('extensions'); await wb.openAndShow(${F('config/app.toml')}).catch(() => {}); return true`); await closePanel(); await sleep(1500);
  });

  return done;
}
