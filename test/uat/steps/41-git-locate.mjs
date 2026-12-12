// UAT: which Git TextMason uses — "Git: Show Git Version", the git.path setting, and the missing-Git panel.
export default async ({ step, R, until, FX, fs, path }) => {
  const dir = `${FX}-gitlocate`; fs.rmSync(dir, { recursive: true, force: true }); fs.mkdirSync(dir, { recursive: true });

  await step('Git: Show Git Version names the executable and its version', async () => {
    const r = await R(`const i = await registry.run('git.info'); await new Promise((r) => setTimeout(r, 150));
      const t = [...document.querySelectorAll('.toast')].map((n) => n.textContent).join(' | '); return { i, t }`);
    return (/^git version /.test(r.i.version) && r.i.path && r.t.includes(r.i.version) && r.t.includes(r.i.path)) || r;
  });

  await step('Git: a git.path that does not exist falls back to the Git found on PATH', async () => {
    const r = await R(`const { saveSettings } = await import('/features/settings.mjs'); const { invoke } = await import('/util.mjs');
      await saveSettings({ 'git.path': ${JSON.stringify(path.join(dir, 'missing', 'git'))} }); const i = await invoke('git:info');
      await saveSettings({ 'git.path': '' }); return { source: i.source, version: i.version }`);
    return (r.source !== 'setting' && /^git version /.test(r.version)) || r;
  });

  await step('Git: the Source Control view shows install help when Git is missing', async () => {
    const r = await R(`const Git = await import('/features/git.mjs'); await a.revealView('git');
      Git.gitState.root = null; Git.gitState.missing = 'Git was not found. Install Git.'; (await import('/features/sidebar.mjs')).refreshView('git');
      const body = document.getElementById('sidebar-body'); const buttons = [...body.querySelectorAll('.btn')].map((b) => b.textContent);
      const msg = body.querySelector('.git-missing')?.textContent; Git.gitState.missing = null; Git.gitState.checkedFor = undefined; await Git.refreshGit(); return { msg, buttons }`);
    return (r.msg === 'Git was not found. Install Git.' && ['Download Git', 'Locate Git…', 'Check again'].every((b) => r.buttons.includes(b))) || r;
  });
};
