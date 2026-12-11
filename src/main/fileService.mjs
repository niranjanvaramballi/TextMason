// FileService: read with encoding detection, safe save, directory ops, watching (FR-F*, FR-E*, NFR-03).
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';
import crypto from 'node:crypto';
import { decode, encode, isBinary, unrepresentable, detectEncoding } from '../core/encoding.mjs';
import { detectEol } from '../core/textTools.mjs';

export const CHUNK = 4 * 1024 * 1024; // max text per IPC message (TA-5)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export class FileService {
  constructor({ backupDir, getSettings }) {
    this.backupDir = backupDir; this.getSettings = getSettings;
    this.pendingReads = new Map(); this.pendingWrites = new Map(); this.ownWrites = new Map();
    fs.mkdirSync(backupDir, { recursive: true });
  }

  async stat(p) {
    try { const s = await fsp.stat(p); return { exists: true, size: s.size, mtime: s.mtimeMs, isDir: s.isDirectory(), readonly: !(s.mode & 0o200), ctime: s.birthtimeMs }; }
    catch { return { exists: false }; }
  }

  /** Open a file. Large or binary files return a descriptor instead of text. */
  async read(p, { encoding = null, force = false } = {}) {
    const st = await fsp.stat(p);
    if (st.isDirectory()) throw new Error('Is a directory');
    const s = this.getSettings();
    const threshold = (s['files.largeFileThresholdMB'] ?? 32) * 1024 * 1024;
    const base = { path: p, size: st.size, mtime: st.mtimeMs, readonly: !(st.mode & 0o200) };
    if (st.size > threshold && !force) return { ...base, large: true };
    const buf = await fsp.readFile(p);
    if (!encoding && isBinary(buf) && !force) return { ...base, binary: true };
    const d = decode(buf, encoding, s['files.fallbackEncoding'] || 'windows1252');
    const eol = detectEol(d.text) || (s['files.eol'] === 'LF' ? 'LF' : s['files.eol'] === 'CRLF' ? 'CRLF' : process.platform === 'win32' ? 'CRLF' : 'LF');
    const mixed = /\r\n/.test(d.text) && /(^|[^\r])\n/.test(d.text);
    const result = { ...base, encoding: d.encoding, bom: d.bom, lossless: d.lossless, eol, mixedEol: mixed };
    if (d.text.length <= CHUNK) return { ...result, text: d.text };
    const id = Math.random().toString(36).slice(2);
    const chunks = []; for (let i = 0; i < d.text.length; i += CHUNK) chunks.push(d.text.slice(i, i + CHUNK));
    this.pendingReads.set(id, chunks); setTimeout(() => this.pendingReads.delete(id), 120000).unref(); // BUG-003
    return { ...result, chunked: { id, count: chunks.length } };
  }
  readChunk(id, i) { const c = this.pendingReads.get(id); if (!c) throw new Error('expired'); const t = c[i]; if (i === c.length - 1) this.pendingReads.delete(id); return t; }

  writeBegin() { const id = Math.random().toString(36).slice(2); this.pendingWrites.set(id, []); return id; }
  writeChunk(id, text) { this.pendingWrites.get(id).push(text); }
  async writeEnd(id, p, opts) { const t = this.pendingWrites.get(id).join(''); this.pendingWrites.delete(id); return this.write(p, t, opts); }

  /**
   * Safe save (NFR-03): backup previous bytes, write in place, retry on EBUSY/EPERM.
   * opts: {encoding, eol:'CRLF'|'LF'|'CR'|null, onUnrepresentable:'ask'|'utf8'|'replace', clearReadonly}
   */
  async write(p, text, opts = {}) {
    let encoding = opts.encoding || 'utf8';
    if (opts.eol) text = text.replace(/\r\n|\r|\n/g, { CRLF: '\r\n', LF: '\n', CR: '\r' }[opts.eol]);
    const bad = unrepresentable(text, encoding);
    if (bad.length) {
      if (!opts.onUnrepresentable || opts.onUnrepresentable === 'ask') return { ok: false, error: 'unrepresentable', chars: bad };
      if (opts.onUnrepresentable === 'utf8') encoding = 'utf8';
    }
    const bytes = encode(text, encoding, { bom: opts.bom !== false });
    const exists = fs.existsSync(p);
    let backup = null;
    if (exists) {
      const st = await fsp.stat(p);
      if (!(st.mode & 0o200)) {
        if (!opts.clearReadonly) return { ok: false, error: 'readonly' };
        await fsp.chmod(p, st.mode | 0o200);
      }
      backup = await this.backup(p); // CR-B02: the previous bytes are always recoverable before we touch the file
    } else await fsp.mkdir(path.dirname(p), { recursive: true });

    const atomic = !exists || !backup; // no backup possible → never overwrite in place
    let lastErr;
    for (let attempt = 0; attempt < 4; attempt++) {
      try {
        if (atomic) {
          const tmp = path.join(path.dirname(p), `.${path.basename(p)}.textmason-${process.pid}-${Date.now()}.tmp`);
          try { await fsp.writeFile(tmp, bytes, { flush: true }); await fsp.rename(tmp, p); } catch (e) { await fsp.unlink(tmp).catch(() => {}); throw e; }
        } else {
          const fh = await fsp.open(p, 'r+');
          try { await fh.write(bytes, 0, bytes.length, 0); await fh.truncate(bytes.length); await fh.sync(); } finally { await fh.close(); }
        }
        const st = await fsp.stat(p);
        this.ownWrites.set(norm(p), { mtime: st.mtimeMs, size: st.size, at: Date.now() });
        return { ok: true, mtime: st.mtimeMs, size: st.size, encoding };
      } catch (e) {
        lastErr = e;
        if (!atomic && backup) await fsp.copyFile(backup, p).catch(() => {}); // restore original after a partial write (e.g. disk full)
        if (!['EBUSY', 'EPERM', 'EACCES'].includes(e.code)) break;
        await sleep(100 * 2 ** attempt);
      }
    }
    return { ok: false, error: lastErr?.code || 'EIO', message: lastErr?.message };
  }

  /** Copy the current bytes to Backups/<name>.<pathhash>.<time>.bak; keep the newest 3 per file. Returns the path or null. */
  async backup(p) {
    try {
      await fsp.mkdir(this.backupDir, { recursive: true });
      const key = `${path.basename(p)}.${crypto.createHash('sha1').update(norm(p)).digest('hex').slice(0, 10)}`; // CR-B03: unique per full path
      const dest = path.join(this.backupDir, `${key}.${Date.now()}.bak`);
      await fsp.copyFile(p, dest); this.pruneBackups(key); return dest;
    } catch { return null; }
  }

  pruneBackups(key) {
    try {
      const re = new RegExp('^' + key.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + '\\.(\\d+)\\.bak$');
      const files = fs.readdirSync(this.backupDir).map((f) => [f, f.match(re)]).filter((x) => x[1]).sort((a, b) => Number(a[1][1]) - Number(b[1][1]));
      for (const [f] of files.slice(0, Math.max(0, files.length - 3))) fs.unlinkSync(path.join(this.backupDir, f));
    } catch { /* ignore */ }
  }

  isOwnWrite(p, st) { const w = this.ownWrites.get(norm(p)); return !!w && st && Math.abs(w.mtime - st.mtimeMs) < 2 && w.size === st.size; }

  async readBytes(p, offset, length) {
    const fh = await fsp.open(p, 'r');
    try { const buf = Buffer.alloc(length); const { bytesRead } = await fh.read(buf, 0, length, offset); return new Uint8Array(buf.subarray(0, bytesRead)); } finally { await fh.close(); }
  }

  async list(dir) {
    const entries = await fsp.readdir(dir, { withFileTypes: true });
    return entries.map((e) => ({ name: e.name, path: path.join(dir, e.name), isDir: e.isDirectory() || (e.isSymbolicLink() && safeIsDir(path.join(dir, e.name))) }))
      .sort((a, b) => (a.isDir === b.isDir ? a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }) : a.isDir ? -1 : 1));
  }
  async mkdir(p) { await fsp.mkdir(p, { recursive: true }); return true; }
  async createFile(p) { await fsp.writeFile(p, '', { flag: 'wx' }); return true; }
  async rename(a, b) { // CR-B10: never overwrite an existing target (case-only renames are allowed)
    if (fs.existsSync(b) && norm(a) !== norm(b)) { const e = new Error(`"${path.basename(b)}" already exists`); e.code = 'EEXIST'; throw e; }
    await fsp.rename(a, b); return true;
  }
  async detectEncodingOf(p) { const fh = await fsp.open(p, 'r'); try { const b = Buffer.alloc(65536); const { bytesRead } = await fh.read(b, 0, b.length, 0); return detectEncoding(b.subarray(0, bytesRead), 'windows1252', true); } finally { await fh.close(); } }
}

function safeIsDir(p) { try { return fs.statSync(p).isDirectory(); } catch { return false; } }
export const norm = (p) => (process.platform === 'win32' || process.platform === 'darwin' ? path.resolve(p).toLowerCase() : path.resolve(p));

/** Watches folders of open files non-recursively (TA-8); emits debounced change events. */
export class FileWatcher {
  constructor(onChange) { this.onChange = onChange; this.dirs = new Map(); this.files = new Set(); this.timers = new Map(); }
  setFiles(paths) {
    this.files = new Set(paths.map(norm));
    const wanted = new Set(paths.map((p) => path.dirname(p)));
    for (const [d, w] of this.dirs) if (!wanted.has(d)) { w.close(); this.dirs.delete(d); }
    for (const d of wanted) {
      if (this.dirs.has(d)) continue;
      try {
        const w = fs.watch(d, { persistent: false }, (ev, name) => { if (!name) return; const full = path.join(d, name.toString()); if (this.files.has(norm(full))) this.bump(full); });
        w.on('error', () => { w.close(); this.dirs.delete(d); });
        this.dirs.set(d, w);
      } catch { /* folder may be gone or unwatchable (UNC): focus re-stat covers it */ }
    }
  }
  bump(p) { clearTimeout(this.timers.get(p)); this.timers.set(p, setTimeout(() => { this.timers.delete(p); this.onChange(p); }, 150)); }
  dispose() { for (const w of this.dirs.values()) w.close(); this.dirs.clear(); }
}
