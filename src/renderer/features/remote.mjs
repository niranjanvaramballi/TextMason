// Remote: FTP / FTPS / SFTP sites in a side bar view, remote files in ordinary editor tabs (saved back with
// remote:write), SSH terminals and terminals inside local Docker / Podman containers. Passwords are never kept here:
// the back end holds them for the session, or in the system credential store when "remember" is ticked.
import { el, icon, invoke, basename } from '../util.mjs';
import { registry } from '../commands.mjs';
import { quickPick, inputBox, toast, ask, formDialog, contextMenu } from '../ui.mjs';
import { registerView, refreshView } from './sidebar.mjs';
import { newRemoteTerminal } from './panel.mjs';
import { detectLanguage } from './languages.mjs';
import * as wb from '../workbench.mjs';
/* global monaco */

const KINDS = [['sftp', 'SFTP (SSH)'], ['ftps', 'FTPS (FTP over TLS)'], ['ftp', 'FTP (unencrypted)']];
const R = { sites: [], conns: new Map(), loaded: false, unavailable: null };
const cleanError = (m) => String(m?.message ?? m).replace(/^Error invoking remote method '[^']+': (Error: )?/, '');
const code = (m) => /^\[([a-z-]+)\]/.exec(m)?.[1] || null;
const plain = (m) => m.replace(/^\[[a-z-]+\] /, '');
const defaultPort = (kind) => (kind === 'sftp' ? 22 : 21);
const siteLabel = (s) => `${s.kind}://${s.user ? s.user + '@' : ''}${s.host}${s.port && s.port !== defaultPort(s.kind) ? ':' + s.port : ''}`;
const connLabel = (c) => `${c.user ? c.user + '@' : ''}${c.host}`;
const parentOf = (p) => { const t = p.replace(/\/+$/, ''); const i = t.lastIndexOf('/'); return i <= 0 ? '/' : t.slice(0, i); };
const joinRemote = (dir, name) => (dir.endsWith('/') ? dir + name : dir + '/' + name);

async function loadSites() {
  try { R.sites = await invoke('remote:sites'); R.unavailable = null; }
  catch (e) { R.unavailable = cleanError(e); R.sites = []; }
  R.loaded = true;
}

// ------------------------------------------------------------------ connecting
async function askSecret(site, kind, message) {
  const passphrase = kind === 'passphrase';
  const r = await formDialog(passphrase ? 'Key passphrase' : `Password for ${siteLabel(site)}`, [
    { id: 'secret', label: passphrase ? 'Passphrase of the private key' : 'Password', type: 'password' },
    { id: 'remember', label: 'Remember in the system credential store', type: 'checkbox', value: false },
  ], { okLabel: 'Connect', description: message });
  return r && { secret: r.secret, remember: r.remember };
}

/** Connect, asking for a password or key passphrase when the server needs one. Returns the connection or null. */
export async function connect(site, first = {}) {
  const auth = { type: site.auth || 'password', keyPath: site.keyPath || undefined, ...first };
  for (let attempt = 0; attempt < 5; attempt++) {
    try {
      const c = await invoke('remote:connect', { kind: site.kind, host: site.host, port: site.port || undefined, user: site.user, auth });
      const conn = { ...c, site, root: site.path || c.home || '/', expanded: new Set() };
      R.conns.set(c.id, conn);
      // Tabs left open from an earlier connection to the same account can save again.
      for (const d of wb.docs.values()) if (d.remote?.closed && d.remote.host === c.host && d.remote.user === c.user && d.remote.kind === c.kind) Object.assign(d.remote, { conn: c.id, closed: false });
      refreshView('remote');
      toast(`Connected to ${connLabel(c)}`, 'ok', { timeout: 2000 });
      return conn;
    } catch (e) {
      const m = cleanError(e); const c = code(m);
      if (c === 'needs-password' || (c === 'auth-failed' && auth.type !== 'key')) {
        const r = await askSecret(site, 'password', c === 'auth-failed' ? 'The server rejected the password. Try again.' : `Sign in to ${site.host}.`); if (!r) return null;
        Object.assign(auth, { password: r.secret, remember: r.remember });
      } else if (c === 'needs-passphrase' || c === 'bad-passphrase') {
        const r = await askSecret(site, 'passphrase', c === 'bad-passphrase' ? 'That passphrase did not unlock the key. Try again.' : `The key ${auth.keyPath || ''} is protected.`); if (!r) return null;
        Object.assign(auth, { passphrase: r.secret, remember: r.remember });
      } else {
        if (!/^(hostkey-rejected|cert-rejected)$/.test(c || '')) toast(`Cannot connect to ${site.host}: ${plain(m)}`, 'err', { timeout: 10000 });
        return null;
      }
    }
  }
  return null;
}

async function siteDialog(site = {}) {
  const s = { kind: 'sftp', auth: 'password', ...site };
  const r = await formDialog(site.id ? 'Edit Site' : 'Connect to Server', [
    { id: 'name', label: 'Name', value: s.name || '', half: true, placeholder: 'optional' },
    { id: 'kind', label: 'Protocol', type: 'select', options: KINDS, value: s.kind, half: true },
    { id: 'host', label: 'Host', value: s.host || '', half: true, placeholder: 'example.com' },
    { id: 'port', label: 'Port', type: 'number', value: s.port || '', half: true, placeholder: '22 for SFTP, 21 for FTP' },
    { id: 'user', label: 'User', value: s.user || '', half: true, placeholder: 'empty = anonymous FTP' },
    { id: 'auth', label: 'Sign in with', type: 'select', options: [['password', 'Password'], ['key', 'Private key (SFTP)']], value: s.auth, half: true },
    { id: 'keyPath', label: 'Private key file', value: s.keyPath || '', placeholder: '~/.ssh/id_ed25519', hint: 'For key sign-in. Empty: the usual files in ~/.ssh are tried.' },
    { id: 'secret', label: 'Password or key passphrase', type: 'password', hint: 'Leave empty to be asked when needed.' },
    { id: 'remember', label: 'Remember the password in the system credential store', type: 'checkbox', value: false },
    { id: 'path', label: 'Start folder', value: s.path || '', placeholder: 'home folder' },
    { id: 'save', label: 'Save this site', type: 'checkbox', value: true },
  ], { okLabel: site.id ? 'Save' : 'Connect' });
  if (!r) return null;
  const out = { ...site, name: r.name.trim(), kind: r.kind, host: r.host.trim(), port: r.port > 0 ? r.port : null, user: r.user.trim(), auth: r.kind === 'sftp' ? r.auth : 'password', keyPath: r.keyPath.trim() || null, path: r.path.trim() || null };
  if (!out.host) { toast('Enter a host name.', 'warn'); return null; }
  return { site: out, secret: r.secret, remember: r.remember, save: r.save };
}

async function newConnection(site) {
  const d = await siteDialog(site); if (!d) return;
  let s = d.site;
  if (d.save) { try { s = await invoke('remote:saveSite', s); await loadSites(); } catch (e) { toast(cleanError(e), 'err'); return; } }
  const first = d.secret ? (s.auth === 'key' ? { passphrase: d.secret, remember: d.remember } : { password: d.secret, remember: d.remember }) : {};
  await connect(s, first);
}

async function editSite(site) {
  const d = await siteDialog(site); if (!d) return;
  try { await invoke('remote:saveSite', d.site); await loadSites(); refreshView('remote'); } catch (e) { toast(cleanError(e), 'err'); }
}

async function deleteSite(site) {
  if ((await ask(`Delete the saved site ${site.name}?`, ['Delete', 'Cancel'], { type: 'warning', detail: 'Its remembered password or passphrase is removed from the credential store too.' })) !== 0) return;
  await invoke('remote:deleteSite', site.id).catch((e) => toast(cleanError(e), 'err'));
  await loadSites(); refreshView('remote');
}

async function disconnect(conn) {
  const open = [...wb.docs.values()].filter((d) => d.remote?.conn === conn.id);
  if (open.some((d) => d.dirty) && (await ask(`Disconnect from ${connLabel(conn)}?`, ['Disconnect', 'Cancel'], { type: 'warning', detail: 'Open remote files have unsaved changes; they can no longer be saved to the server.' })) !== 0) return;
  await invoke('remote:disconnect', conn.id).catch(() => {});
  R.conns.delete(conn.id);
  for (const d of open) d.remote.closed = true;
  refreshView('remote');
}

// ------------------------------------------------------------------ remote documents
function decodeText(bytes) {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes || []);
  if (u8.subarray(0, 8192).includes(0)) return null;
  const bom = u8[0] === 0xEF && u8[1] === 0xBB && u8[2] === 0xBF;
  try { return { text: new TextDecoder('utf-8', { fatal: true }).decode(bom ? u8.subarray(3) : u8), bom, lossless: true }; }
  catch { return { text: new TextDecoder('windows-1252').decode(u8), bom: false, lossless: false }; }
}

/** Open a remote file in a normal editor tab; saving writes it back to the server. */
export async function openRemote(conn, path) {
  const existing = [...wb.docs.values()].find((d) => d.remote?.conn === conn.id && d.remote.path === path);
  if (existing) { wb.showDoc(existing.id); return existing; }
  let bytes;
  try { bytes = await invoke('remote:read', conn.id, path); } catch (e) { toast(`Cannot open ${basename(path)}: ${cleanError(e)}`, 'err'); return null; }
  const dec = decodeText(bytes);
  if (!dec) { toast(`${basename(path)} looks like a binary file; remote files open as text only.`, 'warn'); return null; }
  const eol = /\r\n/.test(dec.text.slice(0, 65536)) ? 'CRLF' : 'LF';
  const doc = wb.newUntitled({ text: dec.text, language: detectLanguage(path, dec.text.slice(0, 300)), title: `${basename(path)} — ${conn.host}` });
  Object.assign(doc, { eol, bom: dec.bom, lossless: dec.lossless, readOnly: !dec.lossless, remote: { conn: conn.id, path, host: conn.host, user: conn.user, kind: conn.kind, save: saveRemote } });
  doc.model.setEOL(eol === 'CRLF' ? monaco.editor.EndOfLineSequence.CRLF : monaco.editor.EndOfLineSequence.LF);
  doc.markSaved();
  wb.showDoc(doc.id);
  if (!dec.lossless) toast(`${basename(path)} is not UTF-8; opened read-only to protect its bytes.`, 'warn', { timeout: 8000 });
  return doc;
}

async function saveRemote(doc, { saveAs = false } = {}) {
  const r = doc.remote;
  if (r.closed || !R.conns.has(r.conn)) { toast(`Not connected to ${r.host}. Reconnect from the Remote view, then save again.`, 'err', { timeout: 8000 }); return false; }
  let path = r.path;
  if (saveAs) { const p = await inputBox({ prompt: `Save on ${r.host} as`, value: path }); if (!p) return false; path = p; }
  const text = doc.model.getValue();
  const body = new TextEncoder().encode(text);
  const data = doc.bom ? new Uint8Array([0xEF, 0xBB, 0xBF, ...body]) : body;
  try { await invoke('remote:write', r.conn, path, data); }
  catch (e) { toast(`Save to ${r.host} failed: ${cleanError(e)}`, 'err', { timeout: 10000 }); return false; }
  if (path !== r.path) { r.path = path; doc.title = `${basename(path)} — ${r.host}`; wb.renderAllTabs(); }
  doc.markSaved(); invoke('hotexit:remove', doc.id);
  toast(`Saved to ${r.host}`, 'ok', { timeout: 1500 });
  refreshView('remote');
  return true;
}

// ------------------------------------------------------------------ side bar view
async function renderView(body) {
  if (!R.loaded) await loadSites();
  if (R.unavailable) { body.append(el('div', { class: 'pad muted' }, 'Remote editing is not available in this build.')); return; }
  body.append(el('div', { class: 'btn-row' }, el('button', { class: 'btn primary', onclick: () => newConnection() }, 'Connect to Server…'), el('button', { class: 'btn', onclick: () => registry.run('remote.attachContainer') }, 'Attach to Container…')));
  body.append(el('div', { class: 'section-h' }, el('span', { class: 't' }, `Saved Sites (${R.sites.length})`)));
  if (!R.sites.length) body.append(el('div', { class: 'pad muted small' }, 'No saved sites yet.'));
  for (const s of R.sites) {
    const row = el('div', { class: 'row-item', style: { paddingLeft: '14px' }, title: siteLabel(s), ondblclick: () => connect(s) },
      el('span', { class: 'label' }, s.name), el('span', { class: 'desc' }, siteLabel(s)),
      el('button', { class: 'icon-btn', title: 'Connect', html: icon('play', 'sm'), onclick: (e) => { e.stopPropagation(); connect(s); } }));
    row.addEventListener('contextmenu', (e) => { e.preventDefault(); contextMenu(e.clientX, e.clientY, [
      { label: 'Connect', run: () => connect(s) },
      ...(s.kind === 'sftp' ? [{ label: 'Open SSH Terminal', run: () => openSshTerminal(s) }] : []),
      { label: 'Edit…', run: () => editSite(s) }, '-', { label: 'Delete', run: () => deleteSite(s) }]); });
    body.append(row);
  }
  for (const c of R.conns.values()) {
    const tree = el('div', { role: 'tree', 'aria-label': connLabel(c) });
    const act = (ic, title, run) => el('button', { class: 'icon-btn', title, 'aria-label': title, html: icon(ic, 'sm'), onclick: (e) => { e.stopPropagation(); run(); } });
    body.append(el('div', { class: 'section-h', title: `${c.kind}://${connLabel(c)}:${c.port}` },
      el('span', { class: 't' }, `${connLabel(c)} · ${c.kind.toUpperCase()}`),
      act('up', 'Parent Folder', () => { c.root = parentOf(c.root); refreshView('remote'); }),
      act('newfile', 'New File', () => newEntry(c, c.root, false)), act('newfolder', 'New Folder', () => newEntry(c, c.root, true)),
      c.kind === 'sftp' ? act('terminal', 'Open SSH Terminal', () => shellFor(c)) : null,
      act('refresh', 'Refresh', () => refreshView('remote')), act('close', 'Disconnect', () => disconnect(c))));
    body.append(el('div', { class: 'pad muted small', style: { padding: '0 14px 4px' } }, c.root));
    body.append(tree);
    await renderDir(c, tree, c.root, 0);
  }
}

async function renderDir(c, container, dir, depth) {
  let entries;
  try { entries = await invoke('remote:list', c.id, dir); } catch (e) { container.append(el('div', { class: 'pad muted small' }, cleanError(e))); return; }
  for (const e of entries) {
    const folderish = e.type === 'dir' || e.type === 'symlink';
    const open = c.expanded.has(e.path);
    const row = el('div', { class: 'row-item', role: 'treeitem', 'aria-expanded': folderish ? String(open) : null, style: { paddingLeft: 6 + depth * 12 + 'px' }, title: e.path },
      el('span', { class: 'twisty' }, folderish ? (open ? '▾' : '▸') : ''), el('span', { class: 'label' }, e.name), e.link ? el('span', { class: 'desc' }, 'link') : null);
    const kids = el('div');
    row.addEventListener('click', async () => {
      if (!folderish) { openRemote(c, e.path); return; }
      if (c.expanded.has(e.path)) { c.expanded.delete(e.path); kids.innerHTML = ''; row.firstChild.textContent = '▸'; return; }
      c.expanded.add(e.path); row.firstChild.textContent = '▾'; await renderDir(c, kids, e.path, depth + 1);
      // A link of unknown type that cannot be listed is a file link.
      if (e.type === 'symlink' && kids.querySelector('.pad')) { c.expanded.delete(e.path); kids.innerHTML = ''; row.firstChild.textContent = ''; openRemote(c, e.path); }
    });
    row.addEventListener('contextmenu', (ev) => { ev.preventDefault(); contextMenu(ev.clientX, ev.clientY, [
      ...(folderish ? [{ label: 'Open as Root', run: () => { c.root = e.path; refreshView('remote'); } }, { label: 'New File…', run: () => newEntry(c, e.path, false) }, { label: 'New Folder…', run: () => newEntry(c, e.path, true) }] : [{ label: 'Open', run: () => openRemote(c, e.path) }]),
      { label: 'Rename…', run: () => renameEntry(c, e) }, { label: 'Copy Path', run: () => invoke('clipboard:write', e.path) }, '-', { label: 'Delete', run: () => deleteEntry(c, e) }]); });
    container.append(row, kids);
    if (folderish && open) await renderDir(c, kids, e.path, depth + 1);
  }
}

async function newEntry(c, dir, folder) {
  const name = await inputBox({ prompt: folder ? `New folder in ${dir}` : `New file in ${dir}` }); if (!name) return;
  if (name.includes('/')) { toast('Enter a name without "/".', 'warn'); return; }
  const p = joinRemote(dir, name);
  try {
    if (folder) await invoke('remote:mkdir', c.id, p); else await invoke('remote:write', c.id, p, new Uint8Array());
    c.expanded.add(dir); refreshView('remote'); if (!folder) openRemote(c, p);
  } catch (e) { toast(cleanError(e), 'err'); }
}

async function renameEntry(c, e) {
  const name = await inputBox({ prompt: `Rename ${e.name}`, value: e.name }); if (!name || name === e.name) return;
  const to = joinRemote(parentOf(e.path), name);
  try {
    await invoke('remote:rename', c.id, e.path, to);
    for (const d of wb.docs.values()) if (d.remote?.conn === c.id && d.remote.path === e.path) { d.remote.path = to; d.title = `${name} — ${c.host}`; }
    wb.renderAllTabs(); refreshView('remote');
  } catch (err) { toast(cleanError(err), 'err'); }
}

async function deleteEntry(c, e) {
  if ((await ask(`Delete ${e.path} on ${c.host}?`, ['Delete', 'Cancel'], { type: 'warning', detail: e.type === 'dir' ? 'Only an empty folder can be deleted.' : 'This cannot be undone.' })) !== 0) return;
  try { await invoke('remote:delete', c.id, e.path); refreshView('remote'); } catch (err) { toast(cleanError(err), 'err'); }
}

// ------------------------------------------------------------------ terminals
async function shellFor(c) {
  try { await newRemoteTerminal((cols, rows) => invoke('remote:shell', c.id, { cols, rows })); }
  catch (e) { toast(`Cannot open a terminal on ${c.host}: ${cleanError(e)}`, 'err'); }
}

async function openSshTerminal(site) {
  if (site) { const c = [...R.conns.values()].find((x) => x.site?.id && x.site.id === site.id) || (await connect(site)); if (c) await shellFor(c); return; }
  if (!R.loaded) await loadSites();
  const items = [
    ...[...R.conns.values()].filter((c) => c.kind === 'sftp').map((c) => ({ label: connLabel(c), description: 'connected', conn: c })),
    ...R.sites.filter((s) => s.kind === 'sftp').map((s) => ({ label: s.name, description: siteLabel(s), site: s })),
    { label: 'New SSH connection…', description: '', create: true },
  ];
  const pick = await quickPick(items, { placeholder: 'Open an SSH terminal on…', matchOnDescription: true }); if (!pick) return;
  if (pick.conn) return shellFor(pick.conn);
  if (pick.site) return openSshTerminal(pick.site);
  const d = await siteDialog({ kind: 'sftp' }); if (!d) return;
  let s = d.site; if (s.kind !== 'sftp') { toast('An SSH terminal needs the SFTP (SSH) protocol.', 'warn'); return; }
  if (d.save) s = await invoke('remote:saveSite', s).catch(() => s);
  const c = await connect(s, d.secret ? (s.auth === 'key' ? { passphrase: d.secret, remember: d.remember } : { password: d.secret, remember: d.remember }) : {});
  if (c) await shellFor(c);
  await loadSites(); refreshView('remote');
}

async function attachContainer() {
  let r;
  try { r = await invoke('remote:containers'); } catch (e) { toast(cleanError(e), 'err'); return; }
  if (!r.containers.length) {
    const why = r.errors.length ? r.errors.join('; ') : r.engines.length ? 'No containers are running.' : 'Neither Docker nor Podman was found on this computer.';
    toast(why, r.errors.length ? 'err' : 'info', { timeout: 9000 }); return;
  }
  const pick = await quickPick(r.containers.map((c) => ({ label: c.name || c.id, description: `${c.engine} · ${c.image} · ${c.status}`, c })), { placeholder: 'Open a terminal in container…', matchOnDescription: true });
  if (!pick) return;
  const { engine, id, name } = pick.c;
  try { await newRemoteTerminal((cols, rows) => invoke('remote:containerShell', { engine, id, name, cols, rows })); }
  catch (e) { toast(`Cannot open a terminal in ${name || id}: ${cleanError(e)}`, 'err'); }
}

export function installRemote() {
  registerView('remote', 'Remote', renderView, () => [
    { icon: 'plus', title: 'Connect to Server…', run: () => newConnection() },
    { icon: 'refresh', title: 'Refresh', run: async () => { await loadSites(); refreshView('remote'); } },
  ]);
  const C = (id, title, run) => registry.register(id, { title, run, category: 'Remote' });
  C('remote.connect', 'Remote: Connect to Server…', () => newConnection());
  C('remote.openSshTerminal', 'Remote: Open SSH Terminal', () => openSshTerminal());
  C('remote.attachContainer', 'Remote: Attach to Container', attachContainer);
  C('remote.disconnect', 'Remote: Disconnect…', async () => {
    const list = [...R.conns.values()]; if (!list.length) { toast('No remote connections are open.', 'info'); return; }
    const pick = list.length === 1 ? { c: list[0] } : await quickPick(list.map((c) => ({ label: connLabel(c), description: c.kind, c })), { placeholder: 'Disconnect from…' });
    if (pick) await disconnect(pick.c);
  });
}
