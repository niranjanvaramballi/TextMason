// Minimal ZIP reader for extension packages: stored and deflated entries only.
// Refuses anything that could escape the target folder or exhaust the disk: absolute paths, "..",
// symlinks, encrypted entries, ZIP64 and archives that expand beyond maxBytes.
import zlib from 'node:zlib';

export const MAX_EXTENSION_BYTES = 100 * 1024 * 1024;
const EOCD = 0x06054b50, CEN = 0x02014b50, LOC = 0x04034b50;

export class ZipError extends Error {}
const fail = (m) => { throw new ZipError(m); };

const RESERVED = /^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³]|conin\$|conout\$)$/i;

/** Normalised forward-slash path for a ZIP entry name, or throws if the name is unsafe on any platform. */
export function safeEntryPath(name) {
  if (!name || /[\0-\x1f]/.test(name)) fail(`invalid entry name: ${JSON.stringify(name)}`);
  const p = name.replace(/\\/g, '/');
  if (p.startsWith('/') || /^[A-Za-z]:/.test(p)) fail(`absolute path in archive: ${name}`);
  const parts = p.split('/').filter((x) => x && x !== '.');
  if (parts.includes('..')) fail(`path traversal in archive: ${name}`);
  if (!parts.length) fail(`invalid entry name: ${JSON.stringify(name)}`);
  for (const part of parts) {
    if (/[<>:"|?*]/.test(part)) fail(`character not allowed in file names (${part}): ${name}`); // ":" also covers NTFS alternate data streams
    if (/[. ]$/.test(part)) fail(`file names may not end with a dot or space: ${name}`);
    if (RESERVED.test(part.split('.')[0].trimEnd())) fail(`reserved device name: ${name}`);
  }
  return parts.join('/');
}

function findEnd(buf) {
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i--) if (buf.readUInt32LE(i) === EOCD) return i;
  return fail('not a ZIP archive (no end of central directory)');
}

/** Read every entry: [{ path, dir, data }] (data is a Buffer; empty for directories). */
export function readZip(buf, { maxBytes = MAX_EXTENSION_BYTES } = {}) {
  if (!Buffer.isBuffer(buf)) fail('expected a Buffer');
  if (buf.length > maxBytes) fail(`archive is larger than ${maxBytes / 1048576} MB`);
  if (buf.length < 22) fail('not a ZIP archive (too small)');
  const end = findEnd(buf);
  const count = buf.readUInt16LE(end + 10); let off = buf.readUInt32LE(end + 16);
  if (count === 0xffff || off === 0xffffffff) fail('ZIP64 archives are not supported');
  const entries = []; const files = new Set(); const dirs = new Set(); const explicitDirs = new Set(); let total = 0;
  for (let i = 0; i < count; i++) {
    if (off + 46 > buf.length || buf.readUInt32LE(off) !== CEN) fail('corrupt central directory');
    const madeBy = buf.readUInt16LE(off + 4) >> 8; const flags = buf.readUInt16LE(off + 8); const method = buf.readUInt16LE(off + 10);
    const crc = buf.readUInt32LE(off + 16); const csize = buf.readUInt32LE(off + 20); const usize = buf.readUInt32LE(off + 24);
    const nlen = buf.readUInt16LE(off + 28); const xlen = buf.readUInt16LE(off + 30); const clen = buf.readUInt16LE(off + 32);
    const attr = buf.readUInt32LE(off + 38); const local = buf.readUInt32LE(off + 42);
    const raw = buf.subarray(off + 46, off + 46 + nlen).toString(flags & 0x800 ? 'utf8' : 'latin1');
    off += 46 + nlen + xlen + clen;
    const path = safeEntryPath(raw); const dir = raw.endsWith('/') || raw.endsWith('\\');
    if (madeBy === 3 && ((attr >>> 16) & 0o170000) === 0o120000) fail(`symbolic link in archive: ${raw}`);
    if (flags & 1) fail(`encrypted entry: ${raw}`);
    // names that differ only in case or Unicode normalisation are the same file on Windows and macOS
    const key = path.normalize('NFC').toLowerCase(); const parts = key.split('/');
    for (let k = 1; k < parts.length; k++) { const up = parts.slice(0, k).join('/'); if (files.has(up)) fail(`"${up}" is both a file and a folder`); dirs.add(up); }
    if (files.has(key) || (dir ? explicitDirs.has(key) : dirs.has(key))) fail(files.has(key) || dir ? `duplicate entry: ${raw}` : `"${raw}" is both a file and a folder`);
    if (dir) { explicitDirs.add(key); dirs.add(key); entries.push({ path, dir: true, data: Buffer.alloc(0) }); continue; }
    files.add(key);
    total += usize; if (total > maxBytes) fail(`archive expands to more than ${maxBytes / 1048576} MB`);
    if (local + 30 > buf.length || buf.readUInt32LE(local) !== LOC) fail(`corrupt local header: ${raw}`);
    const start = local + 30 + buf.readUInt16LE(local + 26) + buf.readUInt16LE(local + 28);
    const comp = buf.subarray(start, start + csize); if (comp.length !== csize) fail(`truncated entry: ${raw}`);
    let data;
    if (method === 0) data = Buffer.from(comp);
    else if (method === 8) { try { data = zlib.inflateRawSync(comp, { maxOutputLength: Math.max(usize, 1) }); } catch (e) { fail(`cannot inflate ${raw}: ${e.message}`); } }
    else fail(`unsupported compression method ${method}: ${raw}`);
    if (data.length !== usize || zlib.crc32(data) !== crc) fail(`checksum mismatch: ${raw}`);
    entries.push({ path, dir: false, data });
  }
  return entries;
}
