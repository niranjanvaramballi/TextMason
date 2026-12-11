// UAT: Git operations from Source Control — commit with Ctrl+Enter, branches, merge conflict in the merge view,
// push to a local bare remote with ahead/behind, stash + pop, blame annotations, history graph, Run Git Command.
import { execFileSync } from 'node:child_process';

export default async ({ step, R, key, type, sleep, until, FX, CTRL, fs, path }) => {
  const base = `${FX}-gitops`; fs.rmSync(base, { recursive: true, force: true });
  const repo = path.join(base, 'repo'); const bare = path.join(base, 'remote.git'); fs.mkdirSync(repo, { recursive: true }); fs.mkdirSync(bare);
  const env = { ...process.env, GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_NAME: 'U', GIT_AUTHOR_EMAIL: 'u@t', GIT_COMMITTER_NAME: 'U', GIT_COMMITTER_EMAIL: 'u@t' };
  const g = (...a) => execFileSync('git', a, { cwd: repo, stdio: 'pipe', env }).toString();
  execFileSync('git', ['init', '-q', '--bare', '-b', 'main'], { cwd: bare });
  g('init', '-q', '-b', 'main'); g('config', 'user.name', 'U'); g('config', 'user.email', 'u@t');
  fs.writeFileSync(path.join(repo, 'A.txt'), 'line one\nline two\n'); g('add', '.'); g('commit', '-qm', 'init');
  const J = JSON.stringify; const A = J(path.join(repo, 'A.txt'));
  const G = 'const Git = await import("/features/git.mjs"); const S = Git.gitState;';

  await step('Git ops: commit typed in the Source Control box with Ctrl+Enter', async () => {
    fs.writeFileSync(path.join(repo, 'A.txt'), 'line one\nline two changed\n');
    await R(`await a.openFolder(${J(repo)}); ${G} await Git.refreshGit(); await a.revealView('git');
      [...document.querySelectorAll('#sidebar-body .btn')].find((b) => b.textContent === 'Stage all').click(); return true`);
    await until(`${G} return S.files.length === 1 && S.files[0].staged`);
    await R(`document.querySelector('#sidebar-body .git-msg').focus(); return true`);
    await type('Change line two'); await key('Enter', [CTRL]); await sleep(300);
    await until(`${G} return S.files.length === 0`, 8000);
    const subject = g('log', '-1', '--format=%s').trim();
    const box = await R(`return document.querySelector('#sidebar-body .git-msg').value`);
    return (subject === 'Change line two' && box === '') || { subject, box };
  });

  await step('Git ops: create a branch, switch back and forth', async () => {
    const r = await R(`${G} await registry.run('git.createBranch', { name: 'feature/one' }); const b1 = S.branch;
      await registry.run('git.checkout', { ref: 'main' }); const b2 = S.branch; await registry.run('git.checkout', { ref: 'feature/one' }); return { b1, b2, b3: S.branch, sb: document.getElementById('statusbar').textContent.includes('feature/one') }`);
    return (r.b1 === 'feature/one' && r.b2 === 'main' && r.b3 === 'feature/one' && r.sb) || r;
  });

  await step('Git ops: merge with a conflict resolved in the three-way merge view, then Continue', async () => {
    fs.writeFileSync(path.join(repo, 'A.txt'), 'line one\nfeature side\n'); g('commit', '-qam', 'feature edit');
    g('checkout', '-q', 'main'); fs.writeFileSync(path.join(repo, 'A.txt'), 'line one\nmain side\n'); g('commit', '-qam', 'main edit');
    const r = await R(`${G} await Git.refreshGit(); await registry.run('git.merge', { ref: 'feature/one' }); const st = S.state; const conflicts = S.files.filter((f) => f.conflict).length;
      const banner = document.querySelector('#sidebar-body .git-state')?.textContent || '';
      await registry.run('git.resolveConflict', { file: ${A} }); const md = wb.activeDoc(); const unresolved = md.session.unresolvedCount(); md.actions.decide('right');
      md.onSaved = null; /* the 'stage now?' prompt is native */ await md.save(); await Git.stage(['A.txt'], true);
      await registry.run('git.continue'); return { st, conflicts, banner, unresolved, after: S.state, files: S.files.length }`);
    const merged = fs.readFileSync(path.join(repo, 'A.txt'), 'utf8'); const subject = g('log', '-1', '--format=%s').trim();
    return (r.st === 'merge' && r.conflicts === 1 && /Merge in progress/.test(r.banner) && r.unresolved === 1 && r.after === null && r.files === 0 && merged.includes('feature side') && /Merge branch 'feature\/one'/.test(subject)) || { r, merged, subject };
  });

  await step('Git ops: push to a local bare remote; ahead/behind returns to 0', async () => {
    await R(`${G} await registry.run('git.addRemote', { name: 'origin', url: ${J(bare)} }); await registry.run('git.push'); return true`);
    await until(`${G} return S.upstream === 'origin/main'`); // a refresh started by window focus may land later
    const r = await R(`${G} return { up: S.upstream, a0: S.ahead }`);
    fs.writeFileSync(path.join(repo, 'B.txt'), 'b\n');
    const r2 = await R(`${G} await Git.refreshGit(); await registry.run('git.commitAll', { message: 'add B', yes: true }); const ahead = S.ahead;
      const sync = [...document.querySelectorAll('#statusbar .sb')].map((n) => n.textContent).find((t) => /↓\\d+ ↑\\d+/.test(t));
      await registry.run('git.push'); const sync2 = [...document.querySelectorAll('#statusbar .sb')].map((n) => n.textContent).find((t) => /↓\\d+ ↑\\d+/.test(t));
      return { ahead, sync, after: [S.ahead, S.behind], sync2 }`);
    const remoteHead = execFileSync('git', ['log', '-1', '--format=%s', 'main'], { cwd: bare }).toString().trim();
    return (r.up === 'origin/main' && r.a0 === 0 && r2.ahead === 1 && r2.sync === '↓0 ↑1' && r2.after.join() === '0,0' && r2.sync2 === '↓0 ↑0' && remoteHead === 'add B') || { r, r2, remoteHead };
  });

  await step('Git ops: stash with a message, then pop', async () => {
    fs.writeFileSync(path.join(repo, 'B.txt'), 'work in progress\n');
    const r = await R(`${G} await Git.refreshGit(); await registry.run('git.stash', { message: 'wip B', includeUntracked: false }); const n = S.stashes.length; const msg = S.stashes[0]?.message;
      const listed = document.getElementById('sidebar-body').textContent.includes('Stashes (1)'); const clean = S.files.length;
      await registry.run('git.stashPop', { index: 0 }); return { n, msg, listed, clean, after: S.stashes.length, files: S.files.length }`);
    const text = fs.readFileSync(path.join(repo, 'B.txt'), 'utf8');
    return (r.n === 1 && /wip B/.test(r.msg) && r.listed && r.clean === 0 && r.after === 0 && r.files === 1 && text === 'work in progress\n') || { r, text };
  });

  await step('Git ops: blame toggle shows inline annotations with commit hovers', async () => {
    const r = await R(`${G} await wb.openAndShow(${A}); const on = await registry.run('git.toggleBlame');
      const decos = wb.activeEditor().getModel().getAllDecorations().filter((d) => d.options.after?.inlineClassName === 'git-blame-text' || /git-blame-text/.test(d.options.after?.inlineClassName || ''));
      const hover = wb.activeEditor().getModel().getAllDecorations().map((d) => d.options.hoverMessage).filter(Boolean).flat().map((h) => h.value).join(' ');
      const off = await registry.run('git.toggleBlame'); const left = wb.activeEditor().getModel().getAllDecorations().filter((d) => d.options.after).length;
      return { on, n: decos.length, text: decos.map((d) => d.options.after.content).join('|'), hover: /U/.test(hover) && /main edit|feature edit|Merge/.test(hover), off, left }`);
    return (r.on === true && r.n >= 1 && /U, /.test(r.text) && r.hover && r.off === false && r.left === 0) || r;
  });

  await step('Git ops: history graph lists commits with lanes; clicking opens the changed files', async () => {
    const r = await R(`await registry.run('git.showGraph'); await new Promise((r) => setTimeout(r, 800)); const rows = [...document.querySelectorAll('.git-graph-row')];
      const lanes = rows.filter((x) => x.querySelector('svg circle')).length; const refs = document.querySelector('.git-ref.head')?.textContent;
      rows.find((x) => x.textContent.includes('add B')).click(); await new Promise((r) => setTimeout(r, 500)); const d = wb.activeDoc();
      return { n: rows.length, lanes, refs, kind: d.kind, files: d.entries?.map((e) => e.label).join() }`);
    return (r.n >= 5 && r.lanes === r.n && /main/.test(r.refs) && r.kind === 'changeset' && r.files === 'B.txt') || r;
  });

  await step('Git ops: Run Git Command writes to the Git output; TTY-only commands are refused', async () => {
    const r = await R(`const res = await registry.run('git.runCommand', { line: 'git log --oneline -2' }); const out = document.querySelector('.pview.active')?.textContent || '';
      const tty = await registry.run('git.runCommand', { line: 'rebase -i HEAD~2' }); return { code: res?.code, out: out.includes('── Git: git log --oneline -2') && out.includes('add B'), tty }`);
    return (r.code === 0 && r.out && r.tty === null) || r;
  });

  await R(`await a.openFolder(${J(FX)}); return true`); // the command sweep runs outside this repository
};
