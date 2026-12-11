// Source Control view (FR-GIT-001..008): repository detection, status, stage/unstage, compare with HEAD,
// file history, commit and branch comparison, conflict resolution through the merge view.
import { el, invoke, basename, samePath, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick, toast, ask } from '../ui.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { openDiff, openChangeset } from './compare.mjs';
import { openMerge } from './merge.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const G = { root: null, branch: '', files: [], error: null, checkedFor: undefined };
const sep = () => (window.textmason.platform === 'win32' ? '\\' : '/');
const abs = (rel) => G.root + sep() + rel.split('/').join(sep());
const relOf = (p) => { const r = p.slice(G.root.length).replace(/^[\\/]+/, ''); return r.split(/[\\/]/).join('/'); };
const tempModel = (text, lang, tag) => monaco.editor.createModel(text ?? '', lang || 'plaintext', monaco.Uri.parse(`textmason-git:/${tag}/${Date.now()}-${Math.random().toString(36).slice(2, 7)}`));

let seq = 0;
/** Detect the repository for the open folder (or the active file's folder) and load status. Stale replies are dropped. */
export async function refreshGit() {
  const my = ++seq;
  const dir = state.folder || (wb.activeDoc()?.path ? wb.activeDoc().path.replace(/[\\/][^\\/]*$/, '') : null);
  let root = null; let st = null; let error = null;
  if (dir) {
    root = G.checkedFor === dir ? G.root : await invoke('git:root', dir).catch(() => undefined);
    if (root && my === seq) st = await invoke('git:status', root).catch((e) => { error = e.message; return null; });
  }
  if (my !== seq) return G; // a newer refresh started meanwhile
  if (root !== undefined) G.checkedFor = dir; // an IPC failure is not cached as "no repository"
  Object.assign(G, { root: root || null, branch: st ? st.branch : root ? G.branch : '', files: st ? st.files : root ? G.files : [], error });
  state.gitBranch = G.root ? G.branch : null; emitter.emit('status'); refreshView('git');
  return G;
}
const refreshSoon = debounce(() => { if (G.root) refreshGit(); }, 400);
const needRepo = async () => { if (!G.root) await refreshGit(); if (!G.root) { toast('This folder is not inside a Git repository (or Git is not installed).', 'err'); return false; } return true; };

// ---- view
function renderView(body) {
  if (!G.root) {
    body.append(el('div', { class: 'pad muted' }, state.folder ? 'The open folder is not a Git repository, or Git is not installed.' : 'Open a folder that is a Git repository.'),
      el('div', { class: 'pad' }, el('button', { class: 'btn small', onclick: () => { G.checkedFor = undefined; refreshGit(); } }, 'Check again')));
    return;
  }
  body.append(el('div', { class: 'git-head' }, el('strong', {}, '⎇ ' + G.branch), el('span', { class: 'muted small' }, ' ' + basename(G.root))));
  if (G.error) body.append(el('div', { class: 'pad err small' }, G.error));
  const section = (title, list, actions) => {
    if (!list.length) return;
    body.append(el('div', { class: 'git-sec' }, `${title} (${list.length})`));
    for (const f of list) {
      const row = el('div', { class: 'git-row', tabindex: 0, title: `${f.label} — ${f.path}${f.orig ? ` (from ${f.orig})` : ''}` },
        el('span', { class: `git-st st-${f.conflict ? 'U' : f.untracked ? 'Q' : (f.unstaged ? f.y : f.x)}` }, f.conflict ? '!' : f.untracked ? 'U' : (title === 'Staged' ? f.x : f.y)),
        el('span', { class: 'git-path' }, basename(f.path)), el('span', { class: 'muted small git-dir' }, f.path.includes('/') ? f.path.replace(/\/[^/]*$/, '') : ''),
        ...actions(f));
      row.addEventListener('dblclick', () => (f.conflict ? resolveConflict(f.path) : compareWithHead(abs(f.path), { staged: title === 'Staged' })));
      row.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target === row) row.dispatchEvent(new Event('dblclick')); });
      body.append(row);
    }
  };
  const btn = (label, title, fn) => el('button', { class: 'icon-btn small-text', title, 'aria-label': title, onclick: (e) => { e.stopPropagation(); fn(); } }, label);
  const conflicts = G.files.filter((f) => f.conflict); const staged = G.files.filter((f) => f.staged); const changes = G.files.filter((f) => f.unstaged);
  section('Merge conflicts', conflicts, (f) => [btn('⇄', 'Resolve in merge view', () => resolveConflict(f.path))]);
  section('Staged', staged, (f) => [btn('↶', 'Compare staged with HEAD', () => compareWithHead(abs(f.path), { staged: true })), btn('−', 'Unstage', () => stage([f.path], false))]);
  section('Changes', changes, (f) => [btn('⇆', 'Compare with HEAD', () => compareWithHead(abs(f.path))), btn('+', 'Stage', () => stage([f.path], true))]);
  if (!G.files.length) body.append(el('div', { class: 'pad muted' }, 'No changes. The working tree is clean.'));
  body.append(el('div', { class: 'pad', style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } },
    changes.length ? el('button', { class: 'btn small', onclick: () => stage(changes.map((f) => f.path), true) }, 'Stage all') : null,
    staged.length ? el('button', { class: 'btn small', onclick: () => stage(staged.map((f) => f.path), false) }, 'Unstage all') : null,
    el('button', { class: 'btn small', onclick: () => runCmd('git.compareCommits') }, 'Compare commits…'), el('button', { class: 'btn small', onclick: () => runCmd('git.compareBranches') }, 'Compare branches…')));
}
const runCmd = (id, a) => registry.run(id, a);

// ---- actions
export async function stage(paths, on = true) {
  if (!(await needRepo())) return;
  try { await invoke(on ? 'git:stage' : 'git:unstage', G.root, paths); } catch (e) { toast(`git ${on ? 'add' : 'restore'} failed: ${e.message}`, 'err'); }
  await refreshGit();
}
export async function compareWithHead(file = wb.activeDoc()?.path, { staged = false, rev = 'HEAD' } = {}) {
  if (!file) return toast('Open a file that is in the repository.', 'err');
  if (!(await needRepo())) return;
  const rel = relOf(file); const lang = wb.allTextDocs().find((d) => samePath(d.path, file))?.language;
  const old = await invoke('git:show', G.root, rev, file).catch((e) => { toast(e.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), 'err'); return undefined; }); if (old === undefined) return;
  let right; let rightName; const owned = [];
  if (staged) { right = tempModel(await invoke('git:show', G.root, null, file, 0).catch(() => ''), lang, 'index'); owned.push(right); rightName = `${rel} (staged)`; }
  else { const d = wb.allTextDocs().find((x) => samePath(x.path, file)) || (await wb.openPath(file)); if (!d || d.kind !== 'text') return toast('Only text files can be compared.', 'err'); right = d.model; rightName = `${rel} (working copy)`; }
  const left = tempModel(old ?? '', lang, 'head'); owned.push(left);
  return openDiff({ title: `${basename(file)} (${rev}) ↔ ${staged ? 'staged' : 'working'}`, left, right, leftName: `${rel} @ ${rev}${old == null ? ' (new file)' : ''}`, rightName, owned });
}
async function fileHistory(file = wb.activeDoc()?.path) {
  if (!file) return toast('Open a file that is in the repository.', 'err');
  if (!(await needRepo())) return;
  const log = await invoke('git:log', G.root, file, 300).catch((e) => { toast(e.message, 'err'); return null; }); if (!log) return;
  if (!log.length) return toast('This file has no commit history yet.', 'info');
  const pick = await quickPick(log.map((c) => ({ label: `${c.short}  ${c.subject}`, description: `${c.author} · ${c.date.slice(0, 10)}`, c })), { placeholder: `History of ${basename(file)} — pick a revision to compare with your working copy` });
  if (!pick) return null;
  return compareWithHead(file, { rev: pick.c.hash });
}
async function pickRev(placeholder, kind) {
  if (kind === 'branch') {
    const bs = await invoke('git:branches', G.root); return (await quickPick(bs.map((b) => ({ label: b.name, description: (b.current ? 'current' : '') + (b.remote ? ' remote' : ''), v: b.name })), { placeholder }))?.v;
  }
  const log = await invoke('git:log', G.root, null, 300); return (await quickPick(log.map((c) => ({ label: `${c.short}  ${c.subject}`, description: `${c.author} · ${c.date.slice(0, 10)}`, v: c.hash })), { placeholder }))?.v;
}
/** Changed files between two revisions; opening an entry shows the file at both revisions (FR-GIT-004/005). */
export async function compareRevs(a, b, kind = 'commit') {
  if (!(await needRepo())) return;
  if (!a) a = await pickRev(`First ${kind} (older / base)`, kind); if (!a) return null;
  if (!b) b = await pickRev(`Second ${kind} (newer)`, kind); if (!b) return null;
  let list; try { list = await invoke('git:diffNames', G.root, a, b); } catch (e) { return toast(e.message, 'err'); }
  const short = (r) => (/^[0-9a-f]{40}$/.test(r) ? r.slice(0, 7) : r);
  const entries = list.map((f) => ({ label: f.orig ? `${f.orig} → ${f.path}` : f.path, status: f.status, open: async () => {
    let x; let y;
    try { [x, y] = await Promise.all([f.status === 'A' ? '' : invoke('git:show', G.root, a, abs(f.orig || f.path)), f.status === 'D' ? '' : invoke('git:show', G.root, b, abs(f.path))]); } catch (e) { return toast(e.message.replace(/^Error invoking remote method '[^']+': (Error: )?/, ''), 'err'); }
    const l = tempModel(x, null, 'rev'); const r = tempModel(y, null, 'rev');
    openDiff({ title: `${basename(f.path)} (${short(a)} ↔ ${short(b)})`, left: l, right: r, leftName: `${f.orig || f.path} @ ${short(a)}`, rightName: `${f.path} @ ${short(b)}`, owned: [l, r] });
  } }));
  return openChangeset({ title: `${short(a)} ↔ ${short(b)}`, heading: kind === 'branch' ? 'Branch compare' : 'Commit compare', subtitle: `${entries.length} changed file(s)`, entries });
}
/** Three-way merge from the index stages (base :1, ours :2, theirs :3); saving offers to stage the file (FR-GIT-007). */
export async function resolveConflict(rel) {
  if (!(await needRepo())) return;
  const file = abs(rel);
  const [base, ours, theirs] = await Promise.all([1, 2, 3].map((n) => invoke('git:show', G.root, null, file, n).catch(() => null)));
  if (ours == null && theirs == null) return toast('Git has no conflict stages for this file.', 'err');
  const lang = (await wb.openPath(file).catch(() => null))?.language;
  return openMerge({ base: base ?? '', left: ours ?? '', right: theirs ?? '', labels: { left: `ours (${G.branch})`, right: 'theirs' }, out: file, title: `Conflict: ${rel}`, lang,
    onSaved: async () => { if ((await ask(`Mark ${basename(rel)} as resolved (git add)?`, ['Stage', 'Not now'])) === 0) await stage([rel], true); else await refreshGit(); } });
}

export function installGit() {
  registerView('git', 'Source Control', renderView, () => [{ icon: 'refresh', title: 'Refresh', run: () => refreshGit() }]);
  const R = (id, title, run) => registry.register(id, { title, run, category: 'Git' });
  R('git.refresh', 'Git: Refresh Status', () => refreshGit());
  R('git.compareWithHead', 'Git: Compare with HEAD', (a) => compareWithHead(a?.file));
  R('git.compareStaged', 'Git: Compare Staged with HEAD', (a) => compareWithHead(a?.file, { staged: true }));
  R('git.fileHistory', 'Git: File History…', (a) => fileHistory(a?.file));
  R('git.compareCommits', 'Git: Compare Commits…', (a) => compareRevs(a?.a, a?.b, 'commit'));
  R('git.compareBranches', 'Git: Compare Branches…', (a) => compareRevs(a?.a, a?.b, 'branch'));
  R('git.stageFile', 'Git: Stage Current File', async () => { const p = wb.activeDoc()?.path; if (p && (await needRepo())) await stage([relOf(p)], true); });
  R('git.unstageFile', 'Git: Unstage Current File', async () => { const p = wb.activeDoc()?.path; if (p && (await needRepo())) await stage([relOf(p)], false); });
  R('git.resolveConflict', 'Git: Resolve Conflict in Merge View', async (a) => { if (!(await needRepo())) return; const rel = a?.file ? relOf(a.file) : (wb.activeDoc()?.path ? relOf(wb.activeDoc().path) : null); return rel ? resolveConflict(rel) : null; });
  emitter.on('folder', () => { G.checkedFor = undefined; refreshGit(); });
  emitter.on('doc:saved', refreshSoon);
  addEventListener('focus', refreshSoon);
  setTimeout(() => refreshGit(), 1500);
}
