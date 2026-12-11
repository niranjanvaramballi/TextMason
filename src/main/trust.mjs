// Workspace trust: before TextMason runs anything a folder controls (repo-configured git programs, launch.json
// adapters, workspace-local language servers), the user confirms in a dialog shown by the MAIN process.
// The renderer can ask for the dialog but can never grant trust itself.
// A trusted folder is recorded by real path, device/inode and creation time (where the OS reports it), so a deleted
// and re-created folder is not trusted.
import fsp from 'node:fs/promises';
import path from 'node:path';

let instance = null;

export function createTrust({ file, showDialog, now = () => Date.now() }) {
  let cache = null;
  const load = async () => {
    if (cache) return cache;
    try { const v = JSON.parse(await fsp.readFile(file, 'utf8')); cache = Array.isArray(v.folders) ? v.folders : []; } catch (e) {
      if (e.code !== 'ENOENT') { try { await fsp.rename(file, `${file}.corrupt-${now()}`); } catch { /* keep going with an empty list */ } }
      cache = [];
    }
    return cache;
  };
  const save = async () => { const tmp = `${file}.tmp`; await fsp.writeFile(tmp, JSON.stringify({ folders: cache }, null, 2)); await fsp.rename(tmp, file); };
  /** Real path and identity of a folder, or null when it does not exist. */
  const identify = async (dir) => {
    if (typeof dir !== 'string' || !dir) return null;
    try {
      const real = await fsp.realpath(dir); const st = await fsp.stat(real);
      if (!st.isDirectory()) return null;
      return { path: process.platform === 'linux' ? real : real.toLowerCase(), dev: String(st.dev), ino: String(st.ino), born: String(Math.round(st.birthtimeMs || 0)) };
    } catch { return null; }
  };
  const covers = (entry, id) => entry.dev === id.dev && entry.ino === id.ino && entry.path === id.path && (entry.born ?? id.born) === id.born;
  const isTrusted = async (dir) => {
    const id = await identify(dir); if (!id) return false;
    const list = await load();
    if (list.some((e) => covers(e, id))) return true;
    // a trusted parent folder covers its subfolders (path check only: the parent's own identity is re-checked)
    for (const e of list) {
      if (id.path.startsWith(e.path + path.sep)) { const pid = await identify(e.path); if (pid && covers(e, pid)) return true; }
    }
    return false;
  };
  return {
    identify, isTrusted,
    /** Ask once per folder. `reason` names what TextMason is about to run. Resolves true when trusted. */
    async request(dir, reason) {
      if (await isTrusted(dir)) return true;
      const id = await identify(dir); if (!id) return false;
      if (!(await showDialog({ folder: id.path, reason: String(reason || '').slice(0, 400) }))) return false;
      const list = await load(); list.push({ ...id, at: now() }); await save();
      return true;
    },
    async revoke(dir) { const id = await identify(dir); if (!id) return false; const list = await load(); cache = list.filter((e) => !covers(e, id)); await save(); return true; },
    async list() { return (await load()).map((e) => e.path); },
  };
}

/** The app-wide instance (set once in main.mjs). */
export const setTrust = (t) => { instance = t; };
export const getTrust = () => { if (!instance) throw new Error('Workspace trust is not initialised'); return instance; };

/** Native dialog used by the app. */
export function trustDialog(dialog, getWindow) {
  return async ({ folder, reason }) => {
    const r = await dialog.showMessageBox(getWindow?.() || undefined, {
      type: 'warning', buttons: ['Trust Folder', 'Cancel'], defaultId: 1, cancelId: 1, noLink: true,
      message: `Do you trust the authors of "${path.basename(folder) || folder}"?`,
      detail: `${reason ? reason + '\n\n' : ''}A trusted folder can make TextMason run programs it names: Git hooks and filters, debug adapters from .textmason/launch.json, and language servers installed inside the folder.\n\nFolder: ${folder}`,
    });
    return r.response === 0;
  };
}

export const trustFileFor = (userData) => path.join(userData, 'workspace-trust.json');
