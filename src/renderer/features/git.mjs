// Source Control (FR-GIT): status, staging, commit, sync, branches, merge/rebase/cherry-pick/revert, stash, tags,
// remotes, clean/discard, clone/init, blame, commit graph, interactive rebase and a "Run Git Command…" runner.
// Every Git process runs in the main process; this module only shows state and asks for confirmations.
import { el, invoke, on, basename, samePath, debounce } from '../util.mjs';
import { registry } from '../commands.mjs';
import { state, emitter } from '../state.mjs';
import { quickPick, inputBox, toast, ask, formDialog, contextMenu } from '../ui.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { openDiff, openChangeset } from './compare.mjs';
import { openMerge } from './merge.mjs';
import { output, showPanel } from './panel.mjs';
import { splitArgs, ttyOnlyReason, REBASE_ACTIONS } from '/core/gitParse.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const G = { missing: null, root: null, branch: '', files: [], error: null, checkedFor: undefined, upstream: null, ahead: 0, behind: 0, detached: false, state: null, stashes: [], message: '', amend: false, signoff: false };
const sep = () => (window.textmason.platform === 'win32' ? '\\' : '/');
const abs = (rel) => G.root + sep() + rel.split('/').join(sep());
const relOf = (p) => { const r = p.slice(G.root.length).replace(/^[\\/]+/, ''); return r.split(/[\\/]/).join('/'); };
const tempModel = (text, lang, tag) => monaco.editor.createModel(text ?? '', lang || 'plaintext', monaco.Uri.parse(`textmason-git:/${tag}/${Date.now()}-${Math.random().toString(36).slice(2, 7)}`));
const cleanError = (m) => String(m).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
const short = (r) => (/^[0-9a-f]{40}$/.test(r) ? r.slice(0, 7) : r);
const EMPTY_TREE = '4b825dc642cb6eb9a060e54bf8d69288fbee4904';

let seq = 0;
let latest = null;
/** Detect the repository for the open folder (or the active file's folder) and load status. Stale replies are dropped. */
export function refreshGit() { latest = loadGit(); return latest; }
async function loadGit() {
  const my = ++seq;
  const dir = state.folder || (wb.activeDoc()?.path ? wb.activeDoc().path.replace(/[\\/][^\\/]*$/, '') : null);
  let root = null; let st = null; let error = null; let stashes = [];
  if (dir) {
    G.missing = null;
    root = G.checkedFor === dir ? G.root : await invoke('git:root', dir).catch((e) => { if (/Git was not found/.test(e.message)) G.missing = cleanError(e.message); return undefined; });
    if (root && my === seq) [st, stashes] = await Promise.all([invoke('git:status', root).catch((e) => { error = cleanError(e.message); return null; }), invoke('git:op', 'stashList', root).catch(() => [])]);
  }
  if (my !== seq) return latest; // a newer refresh started meanwhile: answer with its result
  if (root !== undefined) G.checkedFor = dir; // an IPC failure is not cached as "no repository"
  Object.assign(G, { root: root || null, branch: st ? st.branch : root ? G.branch : '', files: st ? st.files : root ? G.files : [], error, stashes });
  if (st) Object.assign(G, { upstream: st.upstream, ahead: st.ahead, behind: st.behind, detached: st.detached, state: st.state });
  else if (!root) Object.assign(G, { upstream: null, ahead: 0, behind: 0, state: null });
  state.gitBranch = G.root ? G.branch : null; emitter.emit('status');
  const box = document.activeElement?.classList?.contains('git-msg') ? document.activeElement : null; const caret = box?.selectionStart;
  refreshView('git'); updateSyncItem();
  if (box) { const n = document.querySelector('#sidebar-body .git-msg'); n?.focus(); n?.setSelectionRange(caret, caret); } // keep typing in the commit box
  return G;
}
const refreshSoon = debounce(() => { if (G.root) refreshGit(); }, 400);
const needRepo = async () => { if (!G.root) await refreshGit(); if (!G.root) { toast(G.missing || 'This folder is not inside a Git repository.', 'err'); return false; } return true; };
const confirm = async (message, button, detail) => (await ask(message, [button, 'Cancel'], { type: 'warning', detail })) === 0;

// ---- running operations
const log = (text, kind = '') => { if (output.el) output.append(text, kind); };
/** Run a named Git operation; shows git's own error and returns null on failure. Operations that need workspace
 * trust make the main process ask the user first; a refusal arrives here as an [untrusted] error. */
export async function gitOp(name, ...args) {
  try { return await invoke('git:op', name, ...args); }
  catch (e) {
    const msg = cleanError(e.message);
    if (msg === 'Cancelled') toast('Git operation cancelled.', 'info');
    else if (msg.startsWith('[untrusted]')) toast('Not done: this repository is not trusted. TextMason only reads untrusted repositories.', 'err', { timeout: 9000 });
    else { toast(msg.replace(/^\[(tty|refused)\] /, ''), 'err', { timeout: 9000 }); log(`git ${name}: ${msg}`, 'err'); }
    return null;
  }
}
/** A write operation followed by a refresh; conflicts point the user to the merge view. */
async function act(name, args, okText) {
  if (!(await needRepo())) return null;
  const r = await gitOp(name, G.root, ...args);
  if (r?.conflict) toast('Conflicts: resolve each file in Source Control (double-click opens the merge view), then Continue.', 'warn', { timeout: 9000 });
  else if (r && r.ok === false) toast(r.output || 'Git reported a problem.', 'err', { timeout: 9000 });
  else if (r && okText) toast(okText, 'ok');
  await refreshGit();
  return r;
}

const running = new Map();
let progressItem = null; let syncItem = null;
function updateProgress() {
  if (!progressItem) return;
  const last = [...running.values()].pop();
  progressItem.style.display = last ? '' : 'none'; if (!last) return;
  progressItem.textContent = `⟳ ${last.title}${last.text ? ' — ' + last.text.slice(0, 60) : ''}  ✕`; progressItem.title = 'Git is running — click to cancel';
  progressItem.onclick = () => invoke('git:cancel', last.op);
}
function updateSyncItem() {
  if (!syncItem) return;
  syncItem.style.display = G.root && !G.detached ? '' : 'none';
  syncItem.textContent = G.upstream ? `↓${G.behind} ↑${G.ahead}` : '☁ Publish';
  syncItem.title = G.upstream ? `Synchronize with ${G.upstream}: pull ${G.behind}, push ${G.ahead} commit(s)` : 'Publish this branch to a remote';
}

// ---- view
function renderView(body) {
  if (!G.root && G.missing) {
    body.append(el('div', { class: 'pad err small git-missing' }, G.missing),
      el('div', { class: 'pad', style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } },
        el('button', { class: 'btn small', onclick: () => invoke('shell:openExternal', 'https://git-scm.com/downloads') }, 'Download Git'),
        el('button', { class: 'btn small', onclick: () => runCmd('git.locate') }, 'Locate Git…'),
        el('button', { class: 'btn small', onclick: () => { G.checkedFor = undefined; refreshGit(); } }, 'Check again')));
    return;
  }
  if (!G.root) {
    body.append(el('div', { class: 'pad muted' }, state.folder ? 'The open folder is not a Git repository.' : 'Open a folder that is a Git repository.'),
      el('div', { class: 'pad', style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } }, el('button', { class: 'btn small', onclick: () => { G.checkedFor = undefined; refreshGit(); } }, 'Check again'),
        state.folder ? el('button', { class: 'btn small', onclick: () => runCmd('git.init', { dir: state.folder }) }, 'Initialize repository') : null, el('button', { class: 'btn small', onclick: () => runCmd('git.clone') }, 'Clone…')));
    return;
  }
  body.append(el('div', { class: 'git-head' }, el('strong', {}, '⎇ ' + G.branch), el('span', { class: 'muted small' }, ' ' + basename(G.root)),
    el('button', { class: 'btn small git-sync', title: syncItem?.title || '', onclick: () => runCmd('git.sync') }, G.upstream ? `↓${G.behind} ↑${G.ahead}` : 'Publish')));
  if (G.error) body.append(el('div', { class: 'pad err small' }, G.error));
  if (G.state) {
    const b = (label, action) => el('button', { class: 'btn small', onclick: () => sequencer(action) }, label);
    body.append(el('div', { class: 'git-state' }, el('span', {}, `${G.state[0].toUpperCase() + G.state.slice(1)} in progress`), b('Continue', 'continue'), G.state !== 'merge' ? b('Skip', 'skip') : null, b('Abort', 'abort')));
  }
  const msg = el('textarea', { class: 'input git-msg', rows: 3, placeholder: `Message (${window.textmason.platform === 'darwin' ? '⌘' : 'Ctrl'}+Enter to commit on "${G.branch}")`, 'aria-label': 'Commit message', spellcheck: 'true' }, G.message);
  msg.addEventListener('input', () => { G.message = msg.value; });
  msg.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); e.stopPropagation(); commit(); } });
  const chk = (label, k, title) => el('label', { class: 'check', title }, el('input', { type: 'checkbox', checked: G[k], onchange: (e) => { G[k] = e.target.checked; } }), label);
  body.append(el('div', { class: 'git-commit' }, msg, el('div', { class: 'git-commit-row' }, chk('Amend', 'amend', 'Replace the last commit'), chk('Sign-off', 'signoff', 'Add a Signed-off-by trailer'), el('span', { style: { flex: 1 } }),
    el('button', { class: 'btn small primary', onclick: () => commit() }, G.amend ? 'Amend' : 'Commit'))));
  const section = (title, list, actions) => {
    if (!list.length) return;
    body.append(el('div', { class: 'git-sec' }, `${title} (${list.length})`));
    for (const f of list) {
      const row = el('div', { class: 'git-row', tabindex: 0, title: `${f.label} — ${f.path}${f.orig ? ` (from ${f.orig})` : ''}` },
        el('span', { class: `git-st st-${f.conflict ? 'U' : f.untracked ? 'Q' : (f.unstaged ? f.y : f.x)}` }, f.conflict ? '!' : f.untracked ? 'U' : (title === 'Staged' ? f.x : f.y)),
        el('span', { class: 'git-path' }, basename(f.path)), el('span', { class: 'muted small git-dir' }, f.path.includes('/') ? f.path.replace(/\/[^/]*$/, '') : ''),
        ...actions(f));
      row.addEventListener('dblclick', () => (f.conflict ? resolveConflict(f.path) : f.untracked ? wb.openAndShow(abs(f.path)) : compareWithHead(abs(f.path), { staged: title === 'Staged' })));
      row.addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target === row) row.dispatchEvent(new Event('dblclick')); });
      body.append(row);
    }
  };
  const btn = (label, title, fn) => el('button', { class: 'icon-btn small-text', title, 'aria-label': title, onclick: (e) => { e.stopPropagation(); fn(); } }, label);
  const conflicts = G.files.filter((f) => f.conflict); const staged = G.files.filter((f) => f.staged); const changes = G.files.filter((f) => f.unstaged);
  section('Merge conflicts', conflicts, (f) => [btn('⇄', 'Resolve in merge view', () => resolveConflict(f.path))]);
  section('Staged', staged, (f) => [btn('↶', 'Compare staged with HEAD', () => compareWithHead(abs(f.path), { staged: true })), btn('−', 'Unstage', () => stage([f.path], false))]);
  section('Changes', changes, (f) => [btn('↺', 'Discard changes', () => discard([f.path])), btn('⇆', 'Compare with HEAD', () => compareWithHead(abs(f.path))), btn('+', 'Stage', () => stage([f.path], true))]);
  if (!G.files.length) body.append(el('div', { class: 'pad muted' }, 'No changes. The working tree is clean.'));
  if (G.stashes.length) {
    body.append(el('div', { class: 'git-sec' }, `Stashes (${G.stashes.length})`));
    for (const s of G.stashes) {
      body.append(el('div', { class: 'git-row', tabindex: 0, title: `${s.ref} — ${s.message}`, ondblclick: () => stashShow(s.index) }, el('span', { class: 'git-path' }, s.message), el('span', { class: 'muted small git-dir' }, s.ref),
        btn('⇆', 'Show changes', () => stashShow(s.index)), btn('↥', 'Apply', () => stashApply(s.index, false)), btn('⇡', 'Pop', () => stashApply(s.index, true)), btn('✕', 'Drop', () => stashDrop(s.index))));
    }
  }
  body.append(el('div', { class: 'pad', style: { display: 'flex', gap: '6px', flexWrap: 'wrap' } },
    changes.length ? el('button', { class: 'btn small', onclick: () => stage(changes.map((f) => f.path), true) }, 'Stage all') : null,
    staged.length ? el('button', { class: 'btn small', onclick: () => stage(staged.map((f) => f.path), false) }, 'Unstage all') : null,
    el('button', { class: 'btn small', onclick: () => runCmd('git.showGraph') }, 'History'), el('button', { class: 'btn small', onclick: () => runCmd('git.checkout') }, 'Branches…'),
    el('button', { class: 'btn small', onclick: () => runCmd('git.compareCommits') }, 'Compare commits…'), el('button', { class: 'btn small', onclick: () => runCmd('git.compareBranches') }, 'Compare branches…'),
    el('button', { class: 'btn small', onclick: () => moreMenu() }, 'More…')));
}
const runCmd = (id, a) => registry.run(id, a);
const moreMenu = async () => { const p = await quickPick(registry.list().filter((c) => c.category === 'Git').map((c) => ({ label: c.title, id: c.id })), { placeholder: 'Git command' }); if (p) return runCmd(p.id); return null; };

// ---- stage, commit, discard
export async function stage(paths, on = true) {
  if (!(await needRepo())) return;
  await gitOp(on ? 'stage' : 'unstage', G.root, paths);
  await refreshGit();
}
/** Commit what is staged; with nothing staged, offer to stage everything first (or do so when `all`). */
export async function commit({ message = G.message, amend = G.amend, signoff = G.signoff, all = false, yes = false } = {}) {
  if (!(await needRepo())) return null;
  if (!String(message).trim() && !amend) { toast('Type a commit message first.', 'err'); return null; }
  const staged = G.files.some((f) => f.staged);
  if (!staged && !amend && !all) {
    if (!G.files.some((f) => f.unstaged)) { toast('There are no changes to commit.', 'info'); return null; }
    if (!yes && !(await confirm('There are no staged changes. Stage all changes (including new files) and commit them?', 'Stage All and Commit'))) return null;
    all = true;
  }
  const r = await act('commit', [{ message, amend, signoff, all }]);
  if (r?.ok) { G.message = ''; G.amend = false; refreshView('git'); toast(amend ? 'Commit amended.' : 'Committed.', 'ok'); }
  return r;
}
async function discard(paths, { yes = false } = {}) {
  if (!(await needRepo()) || !paths.length) return null;
  if (!yes && !(await confirm(`Discard changes in ${paths.length === 1 ? basename(paths[0]) : `${paths.length} files`}?`, 'Discard', 'This cannot be undone. Untracked files are deleted.'))) return null;
  const r = await act('discard', [paths]);
  if (r) toast([r.restored.length ? `Restored ${r.restored.length} file(s)` : '', r.removed.length ? `deleted ${r.removed.join(', ')}` : ''].filter(Boolean).join('; ') || 'Nothing to discard.', 'ok');
  return r;
}

// ---- sync
const pull = (rebase = !!state.settings['git.pullRebase']) => act('pull', [{ rebase }], 'Pulled.');
async function push({ force = false, yes = false, setUpstream = false, remote = null } = {}) {
  if (!(await needRepo())) return null;
  if (force && !yes && !(await confirm(`Force-push "${G.branch}"?`, 'Force Push', 'Uses --force-with-lease: the push fails if the remote has commits you have not fetched. Commits on the remote that are not in your branch are replaced.'))) return null;
  return act('push', [{ force, setUpstream, remote }], 'Pushed.');
}
async function sync() {
  if (!(await needRepo())) return null;
  if (!G.upstream) return push({ setUpstream: true });
  if (G.behind) { const r = await pull(); if (!r || r.conflict || r.ok === false) return r; }
  return G.ahead ? push() : refreshGit();
}

// ---- branches
async function pickRef(placeholder, { remote = true, tags = false } = {}) {
  const bs = await invoke('git:branches', G.root).catch(() => []);
  const items = bs.filter((b) => remote || !b.remote).map((b) => ({ label: b.name, description: (b.current ? 'current' : '') + (b.remote ? ' remote' : ''), v: b.name }));
  if (tags) for (const t of (await gitOp('tags', G.root)) || []) items.push({ label: t.name, description: 'tag', v: t.name });
  return (await quickPick(items, { placeholder }))?.v;
}
async function pickCommit(placeholder, { all = false } = {}) {
  const list = (await gitOp('graph', G.root, { max: 300, all })) || [];
  return (await quickPick(list.map((c) => ({ label: `${c.short}  ${c.subject}`, description: `${c.author} · ${c.date.slice(0, 10)}`, v: c.hash })), { placeholder }))?.v;
}
const validName = (v) => (/^[\p{L}\p{N}_./-]+$/u.test(v) && !/^[-./]|[./]$|\.\.|\/\/|\.lock$/.test(v) ? null : 'That is not a valid name.');
async function createBranch({ name, from, pickFrom = false } = {}) {
  if (!(await needRepo())) return null;
  if (pickFrom && !from) { from = await pickRef('Create the branch from…', { tags: true }); if (!from) return null; }
  name ||= await inputBox({ placeholder: `New branch name${from ? ` (from ${from})` : ''}`, validate: validName }); if (!name) return null;
  return act('branchCreate', [name, from || null], `Switched to new branch ${name}.`);
}
async function checkout(ref) {
  if (!(await needRepo())) return null;
  ref ||= await pickRef('Switch to branch (remote branches create a local tracking branch)…', { tags: true }); if (!ref) return null;
  return act('checkout', [ref]);
}
async function renameBranch({ from, to } = {}) {
  if (!(await needRepo())) return null;
  from ||= await pickRef('Branch to rename', { remote: false }); if (!from) return null;
  to ||= await inputBox({ placeholder: `New name for ${from}`, value: from, validate: validName }); if (!to || to === from) return null;
  return act('branchRename', [from, to], `Renamed ${from} to ${to}.`);
}
async function deleteBranch({ name, force = false, yes = false } = {}) {
  if (!(await needRepo())) return null;
  name ||= await pickRef('Branch to delete', { remote: false }); if (!name) return null;
  if (name === G.branch) return toast('You cannot delete the branch you are on. Switch to another branch first.', 'err');
  const first = await invoke('git:op', 'branchDelete', G.root, name, force).catch((e) => e);
  if (first instanceof Error && !force && /not fully merged/.test(first.message)) {
    if (yes || await confirm(`"${name}" is not fully merged. Delete it anyway?`, 'Force Delete', 'Its commits are lost unless another branch or tag points to them.')) return deleteBranch({ name, force: true });
    return null;
  }
  const r = first instanceof Error ? await gitOp('branchDelete', G.root, name, force) : first; // trust prompt and error display
  if (r) toast(`Branch ${name} deleted.`, 'ok');
  await refreshGit(); return r;
}
async function mergeInto(ref) {
  if (!(await needRepo())) return null;
  ref ||= await pickRef(`Merge into ${G.branch}…`); if (!ref) return null;
  return act('merge', [ref], `Merged ${ref} into ${G.branch}.`);
}
async function rebaseOnto(ref) {
  if (!(await needRepo())) return null;
  ref ||= await pickRef(`Rebase ${G.branch} onto…`); if (!ref) return null;
  return act('rebase', [ref], `Rebased onto ${ref}.`);
}
async function sequencer(action) {
  if (!(await needRepo())) return null;
  if (!G.state) { toast('No merge, rebase, cherry-pick or revert is in progress.', 'info'); return null; }
  if (action === 'skip' && G.state === 'merge') return null;
  return act('sequencer', [G.state, action], action === 'abort' ? `${G.state} aborted.` : null);
}
async function cherryPick(hash) { if (!(await needRepo())) return null; hash ||= await pickCommit('Cherry-pick commit (all branches)…', { all: true }); if (!hash) return null; return act('cherryPick', [hash], 'Cherry-picked.'); }
async function revert(hash) { if (!(await needRepo())) return null; hash ||= await pickCommit('Revert commit…'); if (!hash) return null; return act('revert', [hash], 'Reverted.'); }
async function reset({ mode, ref, yes = false } = {}) {
  if (!(await needRepo())) return null;
  ref ||= await pickCommit(`Reset ${G.branch} to…`); if (!ref) return null;
  mode ||= (await quickPick([{ label: 'Soft', description: 'keep changes staged', v: 'soft' }, { label: 'Mixed', description: 'keep changes in the working tree', v: 'mixed' }, { label: 'Hard', description: 'discard all changes', v: 'hard' }], { placeholder: `Reset to ${short(ref)}` }))?.v;
  if (!mode) return null;
  if (mode === 'hard' && !yes && !(await confirm(`Hard reset "${G.branch}" to ${short(ref)}?`, 'Reset --hard', 'All uncommitted changes to tracked files are lost.'))) return null;
  return act('reset', [mode, ref], `Reset (${mode}) to ${short(ref)}.`);
}

// ---- stash
async function stashPush(opts) {
  if (!(await needRepo())) return null;
  const v = opts || await formDialog('Stash Changes', [{ id: 'message', label: 'Message (optional)', value: '' }, { id: 'includeUntracked', label: 'Include untracked files', type: 'checkbox', value: false }], { okLabel: 'Stash' });
  if (!v) return null;
  return act('stashPush', [v], 'Changes stashed.');
}
async function pickStash(placeholder) { if (!G.stashes.length) { toast('There are no stashes.', 'info'); return null; } return (await quickPick(G.stashes.map((s) => ({ label: s.message, description: s.ref, v: s.index })), { placeholder }))?.v ?? null; }
async function stashApply(index, pop = false) { if (!(await needRepo())) return null; index ??= await pickStash(pop ? 'Pop stash' : 'Apply stash'); if (index == null) return null; return act('stashApply', [index, { pop }], pop ? 'Stash popped.' : 'Stash applied.'); }
async function stashDrop(index, { yes = false } = {}) {
  if (!(await needRepo())) return null; index ??= await pickStash('Drop stash'); if (index == null) return null;
  if (!yes && !(await confirm(`Drop stash@{${index}}?`, 'Drop'))) return null;
  return act('stashDrop', [index]);
}
async function stashShow(index) { if (!(await needRepo())) return null; index ??= await pickStash('Show stash'); if (index == null) return null; return compareRevs(`stash@{${index}}^1`, `stash@{${index}}`, 'commit', { heading: 'Stash', title: `stash@{${index}}` }); }

// ---- tags and remotes
async function createTag({ name, ref = 'HEAD', message } = {}) {
  if (!(await needRepo())) return null;
  const v = name ? { name, message: message || '' } : await formDialog('Create Tag', [{ id: 'name', label: 'Tag name', value: '' }, { id: 'message', label: 'Message (makes an annotated tag)', value: '' }], { okLabel: 'Create', description: `At ${short(ref)}` });
  if (!v?.name) return null; if (validName(v.name)) return toast(validName(v.name), 'err');
  return act('tagCreate', [v.name, ref, v.message], `Tag ${v.name} created.`);
}
async function pickTag(placeholder) { const ts = (await gitOp('tags', G.root)) || []; if (!ts.length) { toast('There are no tags.', 'info'); return null; } return (await quickPick(ts.map((t) => ({ label: t.name, description: t.annotated ? t.subject : 'lightweight', v: t.name })), { placeholder }))?.v; }
async function deleteTag(name) { if (!(await needRepo())) return null; name ||= await pickTag('Delete tag'); if (!name) return null; return act('tagDelete', [name], `Tag ${name} deleted.`); }
async function pushTag(name, remote) { if (!(await needRepo())) return null; name ||= await pickTag('Push tag'); if (!name) return null; remote ||= await pickRemote('Push the tag to'); if (!remote) return null; return act('tagPush', [name, remote], `Tag ${name} pushed.`); }
async function pickRemote(placeholder) { const rs = (await gitOp('remotes', G.root)) || []; if (!rs.length) { toast('This repository has no remotes.', 'info'); return null; } if (rs.length === 1) return rs[0].name; return (await quickPick(rs.map((r) => ({ label: r.name, description: r.fetchUrl, v: r.name })), { placeholder }))?.v; }
async function addRemote({ name, url } = {}) {
  if (!(await needRepo())) return null;
  const v = name && url ? { name, url } : await formDialog('Add Remote', [{ id: 'name', label: 'Name', value: G.upstream ? '' : 'origin' }, { id: 'url', label: 'URL or path', value: '' }], { okLabel: 'Add' });
  if (!v?.name || !v.url) return null;
  return act('remoteAdd', [v.name.trim(), v.url.trim()], `Remote ${v.name} added.`);
}
async function removeRemote(name) { if (!(await needRepo())) return null; name ||= await pickRemote('Remove remote'); if (!name) return null; return act('remoteRemove', [name], `Remote ${name} removed.`); }
async function renameRemote({ from, to } = {}) { if (!(await needRepo())) return null; from ||= await pickRemote('Rename remote'); if (!from) return null; to ||= await inputBox({ placeholder: `New name for ${from}`, value: from }); if (!to || to === from) return null; return act('remoteRename', [from, to]); }

// ---- clean, clone, init
async function clean({ yes = false } = {}) {
  if (!(await needRepo())) return null;
  const list = (await gitOp('cleanPreview', G.root)) || [];
  if (!list.length) { toast('There are no untracked files to remove.', 'info'); return null; }
  if (!yes && !(await confirm(`Delete ${list.length} untracked file(s) and folder(s)?`, 'Delete', list.slice(0, 30).join('\n') + (list.length > 30 ? `\n… and ${list.length - 30} more` : '')))) return null;
  const r = await act('clean', [list]);
  if (r) toast(r.removed.length === list.length ? `Removed ${list.length} untracked item(s).` : `Removed ${r.removed.length} of ${list.length} untracked item(s).`, r.removed.length === list.length ? 'ok' : 'err');
  return r;
}
async function clone({ url, parent, name, open = true } = {}) {
  url ||= await inputBox({ placeholder: 'Repository URL or path to clone' }); if (!url) return null;
  parent ||= await inputBox({ placeholder: 'Folder to clone into (the repository gets its own subfolder)', value: state.folder ? state.folder.replace(/[\\/][^\\/]*$/, '') : state.info?.home || '' }); if (!parent) return null;
  const target = await gitOp('clone', url.trim(), parent.trim(), name || null); if (!target) return null;
  toast(`Cloned into ${target}`, 'ok');
  if (open) await (await import('../app.mjs')).openFolder(target);
  return target;
}
async function init({ dir } = {}) {
  dir ||= await inputBox({ placeholder: 'Folder to initialize as a Git repository', value: state.folder || '' }); if (!dir) return null;
  const root = await gitOp('init', dir); if (!root) return null;
  toast(`Initialized a Git repository in ${root}`, 'ok'); G.checkedFor = undefined; await refreshGit(); return root;
}

// ---- Run Git Command…
async function runGitCommand(line) {
  if (!(await needRepo())) return null;
  line ??= await inputBox({ placeholder: 'git … (for example: log --oneline -10)', prompt: 'Runs git with these arguments in the repository, without a shell' }); if (!line) return null;
  let args; try { args = splitArgs(line.replace(/^\s*git\s+/, '')); } catch (e) { toast(e.message, 'err'); return null; }
  const tty = ttyOnlyReason(args); if (tty) { toast(`${tty} Run it in the terminal instead.`, 'err', { timeout: 8000 }); return null; }
  showPanel('output'); log(`── Git: git ${args.join(' ')}`, 'meta');
  const r = await gitOp('raw', G.root, args); if (!r) return null;
  if (r.stdout) log(r.stdout); if (r.stderr) log(r.stderr, r.ok ? '' : 'err');
  log(`[exit code ${r.code}]`, 'meta'); await refreshGit(); return r;
}

// ---- compare
export async function compareWithHead(file = wb.activeDoc()?.path, { staged = false, rev = 'HEAD' } = {}) {
  if (!file) return toast('Open a file that is in the repository.', 'err');
  if (!(await needRepo())) return;
  const rel = relOf(file); const lang = wb.allTextDocs().find((d) => samePath(d.path, file))?.language;
  const old = await invoke('git:show', G.root, rev, file).catch((e) => { toast(cleanError(e.message), 'err'); return undefined; }); if (old === undefined) return;
  let right; let rightName; const owned = [];
  if (staged) { right = tempModel(await invoke('git:show', G.root, null, file, 0).catch(() => ''), lang, 'index'); owned.push(right); rightName = `${rel} (staged)`; }
  else { const d = wb.allTextDocs().find((x) => samePath(x.path, file)) || (await wb.openPath(file)); if (!d || d.kind !== 'text') return toast('Only text files can be compared.', 'err'); right = d.model; rightName = `${rel} (working copy)`; }
  const left = tempModel(old ?? '', lang, 'head'); owned.push(left);
  return openDiff({ title: `${basename(file)} (${rev}) ↔ ${staged ? 'staged' : 'working'}`, left, right, leftName: `${rel} @ ${rev}${old == null ? ' (new file)' : ''}`, rightName, owned });
}
async function fileHistory(file = wb.activeDoc()?.path) {
  if (!file) return toast('Open a file that is in the repository.', 'err');
  if (!(await needRepo())) return;
  const list = await invoke('git:log', G.root, file, 300).catch((e) => { toast(cleanError(e.message), 'err'); return null; }); if (!list) return;
  if (!list.length) return toast('This file has no commit history yet.', 'info');
  const pick = await quickPick(list.map((c) => ({ label: `${c.short}  ${c.subject}`, description: `${c.author} · ${c.date.slice(0, 10)}`, c })), { placeholder: `History of ${basename(file)} — pick a revision to compare with your working copy` });
  if (!pick) return null;
  return compareWithHead(file, { rev: pick.c.hash });
}
async function pickRev(placeholder, kind) {
  if (kind === 'branch') return pickRef(placeholder);
  const list = await invoke('git:log', G.root, null, 300); return (await quickPick(list.map((c) => ({ label: `${c.short}  ${c.subject}`, description: `${c.author} · ${c.date.slice(0, 10)}`, v: c.hash })), { placeholder }))?.v;
}
/** Changed files between two revisions; opening an entry shows the file at both revisions (FR-GIT-004/005). */
export async function compareRevs(a, b, kind = 'commit', { heading, title } = {}) {
  if (!(await needRepo())) return;
  if (!a) a = await pickRev(`First ${kind} (older / base)`, kind); if (!a) return null;
  if (!b) b = await pickRev(`Second ${kind} (newer)`, kind); if (!b) return null;
  let list; try { list = await invoke('git:diffNames', G.root, a, b); } catch (e) { return toast(cleanError(e.message), 'err'); }
  const entries = list.map((f) => ({ label: f.orig ? `${f.orig} → ${f.path}` : f.path, status: f.status, open: async () => {
    let x; let y;
    try { [x, y] = await Promise.all([f.status === 'A' ? '' : invoke('git:show', G.root, a, abs(f.orig || f.path)), f.status === 'D' ? '' : invoke('git:show', G.root, b, abs(f.path))]); } catch (e) { return toast(cleanError(e.message), 'err'); }
    const l = tempModel(x, null, 'rev'); const r = tempModel(y, null, 'rev');
    openDiff({ title: `${basename(f.path)} (${short(a)} ↔ ${short(b)})`, left: l, right: r, leftName: `${f.orig || f.path} @ ${short(a)}`, rightName: `${f.path} @ ${short(b)}`, owned: [l, r] });
  } }));
  return openChangeset({ title: title || `${short(a)} ↔ ${short(b)}`, heading: heading || (kind === 'branch' ? 'Branch compare' : 'Commit compare'), subtitle: `${entries.length} changed file(s)`, entries });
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

// ---- blame (inline annotations; hover shows the whole commit)
const blames = new Map(); // doc id -> decorations collection
const ago = (sec) => { const d = Date.now() / 1000 - sec; for (const [n, u] of [[31536000, 'year'], [2592000, 'month'], [86400, 'day'], [3600, 'hour'], [60, 'minute']]) if (d >= n) { const k = Math.floor(d / n); return `${k} ${u}${k > 1 ? 's' : ''} ago`; } return 'just now'; };
const md = (s) => String(s).replace(/[!-/:-@[-`{-~]/g, '\\$&'); // CommonMark: any ASCII punctuation may be backslash-escaped
export async function toggleBlame(doc = wb.activeDoc(), { on } = {}) {
  if (!doc?.path || doc.kind !== 'text') return toast('Open a file from the repository to show blame.', 'err');
  const show = on ?? !blames.has(doc.id);
  blames.get(doc.id)?.clear(); blames.delete(doc.id);
  if (!show) return false;
  if (!(await needRepo())) return false;
  const r = await gitOp('blame', G.root, doc.path, doc.model.getValue()); if (!r) return false;
  const ed = wb.activeEditor(); if (!ed || ed.getModel() !== doc.model) return false;
  const decos = []; let prev = null;
  for (const l of r.lines) {
    if (l.line > doc.model.getLineCount()) break;
    const uncommitted = /^0+$/.test(l.hash); const end = doc.model.getLineMaxColumn(l.line);
    const hover = uncommitted ? 'Not committed yet' : `**${md(l.author)}** ${md(`<${l.email}>`)}  \n${new Date(l.time * 1000).toLocaleString()} · \`${l.hash.slice(0, 10)}\`\n\n${md(r.messages[l.hash] || l.summary).replace(/\n/g, '  \n')}`;
    decos.push({ range: new monaco.Range(l.line, 1, l.line, end), options: { hoverMessage: { value: hover }, ...(l.hash !== prev ? { after: { content: `    ${uncommitted ? 'You · uncommitted' : `${l.author}, ${ago(l.time)} · ${l.summary}`}`.slice(0, 120), inlineClassName: 'git-blame-text' } } : {}) } });
    prev = l.hash;
  }
  blames.set(doc.id, ed.createDecorationsCollection(decos));
  return true;
}

// ---- commit graph
function mountGraph({ doc, group, host }) {
  const list = el('div', { class: 'git-graph' }); const allBox = el('input', { type: 'checkbox', checked: doc.all !== false, onchange: (e) => { doc.all = e.target.checked; load(); } });
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'History'), el('span', { class: 'muted' }, basename(doc.root)), el('span', { style: { flex: 1 } }),
    el('label', { class: 'check', style: { margin: 0 } }, allBox, 'All branches'), el('button', { class: 'btn small', onclick: () => load() }, 'Refresh')), list);
  const H = 24; const W = 14; const COLOURS = ['#e8743b', '#3e9fe0', '#6fc28b', '#c678dd', '#e6c25a', '#f0605a', '#56b6c2', '#d19a66'];
  const lane = (x) => x * W + W / 2;
  async function load() {
    const rows = (await gitOp('graph', doc.root, { max: 1000, all: doc.all !== false })) || []; doc.rows = rows;
    list.innerHTML = ''; const width = Math.max(1, ...rows.map((r) => r.width)) * W + 4;
    if (!rows.length) list.append(el('div', { class: 'pad muted' }, 'No commits yet.'));
    for (const c of rows) {
      const svg = c.segments.map(([x1, y1, x2, y2, k]) => `<path d="M${lane(x1)} ${y1 * H} C${lane(x1)} ${(y1 + (y2 - y1) / 2) * H} ${lane(x2)} ${(y1 + (y2 - y1) / 2) * H} ${lane(x2)} ${y2 * H}" stroke="${COLOURS[k % COLOURS.length]}" fill="none" stroke-width="2"/>`).join('')
        + `<circle cx="${lane(c.lane)}" cy="${H / 2}" r="4" fill="${COLOURS[c.colour % COLOURS.length]}"/>`;
      const refs = c.refs.map((r) => el('span', { class: 'git-ref' + (r.startsWith('tag:') ? ' tag' : r.startsWith('HEAD') ? ' head' : '') }, r.replace(/^tag:/, '🏷 ')));
      const row = el('div', { class: 'git-graph-row', tabindex: 0, 'data-hash': c.hash, title: `${c.hash}\n${c.author} <${c.email}>\n${c.date}` },
        el('span', { class: 'git-lanes', style: { width: width + 'px' }, html: `<svg width="${width}" height="${H}">${svg}</svg>` }), ...refs,
        el('span', { class: 'git-subject' }, c.subject), el('span', { class: 'muted small' }, c.author), el('span', { class: 'muted small' }, c.date.slice(0, 10)), el('span', { class: 'muted small mono' }, c.short));
      row.addEventListener('click', () => showCommit(c));
      row.addEventListener('keydown', (e) => { if (e.key === 'Enter') showCommit(c); });
      row.addEventListener('contextmenu', (e) => { e.preventDefault(); commitMenu(e.clientX, e.clientY, c); });
      list.append(row);
    }
  }
  doc.reload = load; load();
  group.custom = { dispose() {}, refresh: load };
}
export const showCommit = (c) => compareRevs(c.parents[0] || EMPTY_TREE, c.hash, 'commit', { heading: `${c.short} ${c.subject}`, title: c.short });
function commitMenu(x, y, c) {
  contextMenu(x, y, [
    { label: 'Show Changes', run: () => showCommit(c) }, '-',
    { label: 'Checkout (Detached)', run: () => checkout(c.hash) }, { label: 'Create Branch Here…', run: () => createBranch({ from: c.hash }) }, { label: 'Create Tag Here…', run: () => createTag({ ref: c.hash }) }, '-',
    { label: 'Cherry-Pick', run: () => act('cherryPick', [c.hash], 'Cherry-picked.') }, { label: 'Revert', run: () => revert(c.hash) },
    { label: `Reset ${G.branch} to Here…`, run: () => reset({ ref: c.hash }) }, { label: 'Interactive Rebase from Here…', run: () => rebaseInteractive(c.hash) }, '-',
    { label: 'Copy Commit Hash', run: () => invoke('clipboard:write', c.hash) },
  ]);
}
async function showGraph() {
  if (!(await needRepo())) return null;
  const open = [...wb.docs.values()].find((d) => d.kind === 'gitgraph' && d.root === G.root);
  if (open) { wb.showDoc(open.id); open.reload?.(); return open; }
  const d = new wb.Doc({ kind: 'gitgraph', title: `History: ${basename(G.root)}`, root: G.root, all: true }); wb.showDoc(d.id); return d;
}

// ---- interactive rebase editor
function mountRebase({ doc, group, host }) {
  const list = el('div', { class: 'git-rebase' });
  const render = () => {
    list.innerHTML = '';
    doc.items.forEach((it, i) => {
      const sel = el('select', { class: 'input', 'aria-label': `Action for ${it.short}`, onchange: (e) => { it.action = e.target.value; render(); } }, ...REBASE_ACTIONS.map((a) => el('option', { value: a, selected: a === it.action }, a)));
      const msg = it.action === 'reword' ? el('input', { class: 'input', value: it.message ?? it.subject, 'aria-label': 'New message', oninput: (e) => { it.message = e.target.value; } }) : el('span', { class: 'git-subject' + (it.action === 'drop' ? ' dropped' : '') }, it.subject);
      const mv = (d) => { const j = i + d; if (j < 0 || j >= doc.items.length) return; [doc.items[i], doc.items[j]] = [doc.items[j], doc.items[i]]; render(); };
      list.append(el('div', { class: 'git-rebase-row' }, sel, el('span', { class: 'mono muted small' }, it.short), msg,
        el('button', { class: 'icon-btn', title: 'Move up (applied earlier)', onclick: () => mv(-1) }, '↑'), el('button', { class: 'icon-btn', title: 'Move down (applied later)', onclick: () => mv(1) }, '↓')));
    });
  };
  host.append(el('div', { class: 'ctoolbar' }, el('strong', {}, 'Interactive rebase'), el('span', { class: 'muted' }, `onto ${short(doc.base)} · top is applied first`), el('span', { style: { flex: 1 } }),
    el('button', { class: 'btn small', onclick: () => wb.closeDoc(doc.id, undefined, { force: true }) }, 'Cancel'), el('button', { class: 'btn small primary', onclick: () => doc.start() }, 'Start Rebase')), list);
  render();
  group.custom = { dispose() {}, refresh: render };
}
async function rebaseInteractive(base) {
  if (!(await needRepo())) return null;
  base ||= await pickCommit(`Rebase commits after… (pick the commit to rebase onto)`); if (!base) return null;
  const plan = await gitOp('rebasePlan', G.root, base); if (!plan) return null;
  if (!plan.length) { toast('There are no commits after that one on this branch.', 'info'); return null; }
  const d = new wb.Doc({ kind: 'gitrebase', title: `Rebase ${G.branch}`, base, root: G.root, items: plan.map((c) => ({ action: 'pick', hash: c.hash, short: c.short, subject: c.subject })) });
  d.start = async () => {
    const messages = Object.fromEntries(d.items.filter((it) => it.action === 'reword' && it.message?.trim()).map((it) => [it.hash, it.message]));
    const r = await act('rebaseInteractive', [base, d.items.map(({ action, hash, subject }) => ({ action, hash, subject })), messages], 'Rebase finished.');
    if (r) await wb.closeDoc(d.id, undefined, { force: true });
    if (r?.ok && G.state === 'rebase') toast('The rebase stopped so you can edit a commit. Amend it, then choose Continue in Source Control.', 'info', { timeout: 9000 });
    return r;
  };
  wb.showDoc(d.id); return d;
}

export function installGit() {
  registerView('git', 'Source Control', renderView, () => [{ icon: 'refresh', title: 'Refresh', run: () => refreshGit() }]);
  emitter.on('custom:mount', (ctx) => { if (ctx.doc.kind === 'gitgraph') mountGraph(ctx); else if (ctx.doc.kind === 'gitrebase') mountRebase(ctx); });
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
  R('git.commit', 'Git: Commit', (a) => commit(a || {}));
  R('git.commitStaged', 'Git: Commit Staged', (a) => commit({ ...a, all: false }));
  R('git.commitAll', 'Git: Commit All', (a) => commit({ ...a, all: true }));
  R('git.commitAmend', 'Git: Commit (Amend)', (a) => commit({ ...a, amend: true }));
  R('git.fetch', 'Git: Fetch', () => act('fetch', [{}], 'Fetched.'));
  R('git.fetchAll', 'Git: Fetch All (Prune)', () => act('fetch', [{ all: true, prune: true }], 'Fetched all remotes.'));
  R('git.pull', 'Git: Pull', () => pull());
  R('git.pullRebase', 'Git: Pull (Rebase)', () => pull(true));
  R('git.push', 'Git: Push', (a) => push(a || {}));
  R('git.forcePush', 'Git: Push (Force with Lease)…', (a) => push({ ...a, force: true }));
  R('git.publish', 'Git: Publish Branch', (a) => push({ ...a, setUpstream: true }));
  R('git.sync', 'Git: Sync (Pull then Push)', () => sync());
  R('git.createBranch', 'Git: Create Branch…', (a) => createBranch(a || {}));
  R('git.createBranchFrom', 'Git: Create Branch From…', (a) => createBranch({ ...a, pickFrom: true }));
  R('git.checkout', 'Git: Switch Branch / Checkout…', (a) => checkout(a?.ref));
  R('git.renameBranch', 'Git: Rename Branch…', (a) => renameBranch(a || {}));
  R('git.deleteBranch', 'Git: Delete Branch…', (a) => deleteBranch(a || {}));
  R('git.merge', 'Git: Merge Branch into Current…', (a) => mergeInto(a?.ref));
  R('git.rebase', 'Git: Rebase Current Branch onto…', (a) => rebaseOnto(a?.ref));
  R('git.rebaseInteractive', 'Git: Interactive Rebase…', (a) => rebaseInteractive(a?.base));
  R('git.continue', 'Git: Continue Merge / Rebase / Cherry-Pick / Revert', () => sequencer('continue'));
  R('git.skip', 'Git: Skip Commit (Rebase / Cherry-Pick / Revert)', () => sequencer('skip'));
  R('git.abort', 'Git: Abort Merge / Rebase / Cherry-Pick / Revert', () => sequencer('abort'));
  R('git.cherryPick', 'Git: Cherry-Pick…', (a) => cherryPick(a?.hash));
  R('git.revert', 'Git: Revert Commit…', (a) => revert(a?.hash));
  R('git.reset', 'Git: Reset Current Branch…', (a) => reset(a || {}));
  R('git.stash', 'Git: Stash…', (a) => stashPush(a));
  R('git.stashApply', 'Git: Apply Stash…', (a) => stashApply(a?.index, false));
  R('git.stashPop', 'Git: Pop Stash…', (a) => stashApply(a?.index, true));
  R('git.stashDrop', 'Git: Drop Stash…', (a) => stashDrop(a?.index, a || {}));
  R('git.stashShow', 'Git: Show Stash…', (a) => stashShow(a?.index));
  R('git.createTag', 'Git: Create Tag…', (a) => createTag(a || {}));
  R('git.deleteTag', 'Git: Delete Tag…', (a) => deleteTag(a?.name));
  R('git.pushTag', 'Git: Push Tag…', (a) => pushTag(a?.name, a?.remote));
  R('git.addRemote', 'Git: Add Remote…', (a) => addRemote(a || {}));
  R('git.removeRemote', 'Git: Remove Remote…', (a) => removeRemote(a?.name));
  R('git.renameRemote', 'Git: Rename Remote…', (a) => renameRemote(a || {}));
  R('git.clean', 'Git: Delete Untracked Files…', (a) => clean(a || {}));
  R('git.discardFile', 'Git: Discard Changes in Current File…', (a) => { const p = a?.file || wb.activeDoc()?.path; return p ? needRepo().then((ok) => ok && discard([relOf(p)], a || {})) : toast('Open a file from the repository first.', 'err'); });
  R('git.clone', 'Git: Clone…', (a) => clone(a || {}));
  R('git.locate', 'Git: Locate Git Executable…', () => locateGit());
  let gitPath = state.settings?.['git.path'];
  emitter.on('settings', (st) => { if (st?.['git.path'] !== gitPath) { gitPath = st?.['git.path']; G.checkedFor = undefined; refreshGit(); } });
  R('git.info', 'Git: Show Git Version', () => showGitInfo());
  R('git.init', 'Git: Initialize Repository…', (a) => init(a || {}));
  R('git.toggleBlame', 'Git: Toggle Blame Annotations', (a) => toggleBlame(undefined, a || {}));
  R('git.showGraph', 'Git: Show History (Graph)', () => showGraph());
  R('git.runCommand', 'Git: Run Git Command…', (a) => runGitCommand(a?.line));

  // status bar: sync button and progress with cancel
  const bar = document.getElementById('statusbar'); const anchor = bar.querySelector('.spacer');
  syncItem = el('div', { class: 'sb click', role: 'button', tabindex: '0', style: { display: 'none' }, onclick: () => runCmd('git.sync') });
  progressItem = el('div', { class: 'sb click git-progress', role: 'button', tabindex: '0', style: { display: 'none' } });
  bar.insertBefore(syncItem, anchor); bar.insertBefore(progressItem, anchor);
  on('git:progress', (p) => {
    if (p.state === 'start') running.set(p.op, { op: p.op, title: p.title, text: '' });
    else if (p.state === 'end') running.delete(p.op);
    else if (running.has(p.op)) running.get(p.op).text = p.text;
    updateProgress();
  });
  on('git:askpass', async ({ id, prompt, secret }) => {
    const v = await formDialog('Git needs your credentials', [{ id: 'answer', label: prompt.trim(), type: secret ? 'password' : 'text', value: '' }], { okLabel: 'OK', description: 'TextMason passes this to Git once and does not store it. Your Git credential helper may remember it.' });
    invoke('git:askpassReply', id, v ? v.answer : null);
  });
  emitter.on('folder', () => { G.checkedFor = undefined; refreshGit(); });
  emitter.on('doc:saved', (d) => { refreshSoon(); if (d && blames.has(d.id)) toggleBlame(d, { on: true }); });
  emitter.on('doc:closed', (d) => blames.delete(d?.id));
  addEventListener('focus', refreshSoon);
  setTimeout(() => refreshGit(), 1500);
}
export { G as gitState };

// ---- which Git is used
const SOURCE = { setting: 'from the git.path setting', path: 'found on PATH', install: 'found in its install folder' };
async function showGitInfo() {
  const i = await invoke('git:info').catch((e) => ({ error: cleanError(e.message) }));
  if (i.error) { toast([i.error, i.hint].filter(Boolean).join(' '), 'err'); return i; }
  toast(`${i.version} — ${i.path} (${SOURCE[i.source] || i.source})`, 'info');
  return i;
}
async function locateGit() {
  let r; try { r = await invoke('git:locate'); } catch (e) { toast(cleanError(e.message), 'err'); return null; }
  if (!r) return null;
  const { saveSettings } = await import('./settings.mjs');
  await saveSettings({ 'git.path': r.path });
  G.checkedFor = undefined; await refreshGit();
  toast(`Using ${r.version} — ${r.path}`, 'info');
  return r;
}
