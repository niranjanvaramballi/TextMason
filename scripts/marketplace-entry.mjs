#!/usr/bin/env node
// Builds a TextMason marketplace index entry from a packaged extension .zip (SHA-256, size and the manifest
// fields), optionally packaging a folder first and writing the entry into an index file.
//
//   node scripts/marketplace-entry.mjs <ext.zip> --download <https url> [--homepage <https url>] [--icon <https url>] [--index <index.json>]
//   node scripts/marketplace-entry.mjs --pack <folder> --out <ext.zip> --download <https url> [...same options]
//
// --pack writes a deterministic zip (sorted entries, fixed timestamps), so packaging the same folder twice gives
// the same SHA-256. Without --index the entry is printed as JSON.
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import zlib from 'node:zlib';

const MAX_BYTES = 100 * 1024 * 1024;
const DOS_DATE = (1 << 5) | 1; // 1980-01-01, the earliest date a zip can hold
const SKIP = new Set(['.git', 'node_modules', '.DS_Store', 'Thumbs.db']);

export function packFolder(dir) {
  const files = [];
  const walk = (d, rel) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true }).sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))) {
      if (SKIP.has(e.name)) continue;
      const r = rel ? `${rel}/${e.name}` : e.name;
      if (e.isSymbolicLink()) throw new Error(`symbolic links cannot be packaged: ${r}`);
      if (e.isDirectory()) walk(path.join(d, e.name), r);
      else if (e.isFile()) files.push([r, fs.readFileSync(path.join(d, e.name))]);
    }
  };
  walk(dir, '');
  if (!files.some(([n]) => n === 'package.json')) throw new Error(`${dir} has no package.json`);
  return zipFiles(files);
}

/** A zip of deflated entries with fixed timestamps; files: [[name, Buffer]] in the order they are stored. */
export function zipFiles(files) {
  const locals = []; const central = []; let offset = 0;
  for (const [name, data] of files) {
    const n = Buffer.from(name, 'utf8'); const comp = zlib.deflateRawSync(data, { level: 9 }); const crc = zlib.crc32(data);
    const lh = Buffer.alloc(30);
    lh.writeUInt32LE(0x04034b50, 0); lh.writeUInt16LE(20, 4); lh.writeUInt16LE(0x800, 6); lh.writeUInt16LE(8, 8); lh.writeUInt16LE(0, 10); lh.writeUInt16LE(DOS_DATE, 12);
    lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(comp.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(n.length, 26);
    const ch = Buffer.alloc(46);
    ch.writeUInt32LE(0x02014b50, 0); ch.writeUInt16LE(20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(0x800, 8); ch.writeUInt16LE(8, 10); ch.writeUInt16LE(0, 12); ch.writeUInt16LE(DOS_DATE, 14);
    ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(comp.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(n.length, 28); ch.writeUInt32LE(offset, 42);
    locals.push(lh, n, comp); central.push(ch, n); offset += 30 + n.length + comp.length;
  }
  const cd = Buffer.concat(central); const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(files.length, 8); end.writeUInt16LE(files.length, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

/** package.json from the archive root or from its single top-level folder (the layouts TextMason accepts). */
export function readManifest(zip) {
  let eocd = -1;
  for (let i = zip.length - 22; i >= Math.max(0, zip.length - 22 - 0xffff); i--) if (zip.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  if (eocd < 0) throw new Error('not a zip archive');
  const count = zip.readUInt16LE(eocd + 10); let p = zip.readUInt32LE(eocd + 16); const entries = new Map();
  for (let i = 0; i < count; i++) {
    if (zip.readUInt32LE(p) !== 0x02014b50) throw new Error('corrupt zip central directory');
    const method = zip.readUInt16LE(p + 10); const csize = zip.readUInt32LE(p + 20); const nlen = zip.readUInt16LE(p + 28);
    const xlen = zip.readUInt16LE(p + 30); const clen = zip.readUInt16LE(p + 32); const local = zip.readUInt32LE(p + 42);
    entries.set(zip.subarray(p + 46, p + 46 + nlen).toString('utf8').replace(/\\/g, '/'), { method, csize, local });
    p += 46 + nlen + xlen + clen;
  }
  const tops = new Set([...entries.keys()].map((n) => n.split('/')[0]));
  const name = entries.has('package.json') ? 'package.json' : tops.size === 1 ? `${[...tops][0]}/package.json` : null;
  const e = name && entries.get(name);
  if (!e) throw new Error('package.json not found at the archive root or in its single top-level folder');
  const start = e.local + 30 + zip.readUInt16LE(e.local + 26) + zip.readUInt16LE(e.local + 28);
  const raw = zip.subarray(start, start + e.csize);
  const data = e.method === 0 ? raw : e.method === 8 ? zlib.inflateRawSync(raw) : null;
  if (!data) throw new Error(`unsupported compression method ${e.method}`);
  return JSON.parse(data.toString('utf8'));
}

const httpsUrl = (u, what) => {
  let url; try { url = new URL(u); } catch { throw new Error(`${what} is not a valid URL: ${u}`); }
  if (url.protocol !== 'https:') throw new Error(`${what} must be an https:// link: ${u}`);
  return u;
};

export function buildEntry(zip, { download, homepage, icon }) {
  if (zip.length > MAX_BYTES) throw new Error('the package is larger than 100 MB');
  const pkg = readManifest(zip);
  for (const k of ['name', 'publisher', 'version']) if (typeof pkg[k] !== 'string' || !pkg[k]) throw new Error(`package.json has no ${k}`);
  if (typeof pkg.engines?.textmason !== 'string') throw new Error('package.json has no engines.textmason');
  const entry = {
    id: `${pkg.publisher}.${pkg.name}`,
    name: pkg.displayName || pkg.name,
    publisher: pkg.publisher,
    description: pkg.description || '',
    version: pkg.version,
    engines: { textmason: pkg.engines.textmason },
    permissions: Array.isArray(pkg.permissions) ? pkg.permissions : [],
    download: httpsUrl(download || '', '--download'),
    sha256: crypto.createHash('sha256').update(zip).digest('hex'),
    size: zip.length,
    homepage: httpsUrl(homepage || pkg.homepage || pkg.repository?.url || '', '--homepage (or "homepage" in package.json)'),
  };
  if (icon) entry.icon = httpsUrl(icon, '--icon');
  return entry;
}

/** Adds or replaces the entry with the same id; entries stay sorted by id so pull requests diff cleanly. */
export function upsert(index, entry) {
  const list = (index?.extensions || []).filter((e) => e.id !== entry.id);
  list.push(entry); list.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  return { schema: 1, extensions: list };
}

function parseArgs(argv) {
  const o = { _: [] };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a.startsWith('--')) { const v = argv[i + 1]; if (v === undefined || v.startsWith('--')) throw new Error(`${a} needs a value`); o[a.slice(2)] = v; i++; } else o._.push(a);
  }
  return o;
}

function main() {
  const o = parseArgs(process.argv.slice(2));
  let zip;
  if (o.pack) {
    if (!o.out) throw new Error('--pack needs --out <file.zip>');
    zip = packFolder(path.resolve(o.pack));
    fs.mkdirSync(path.dirname(path.resolve(o.out)), { recursive: true });
    fs.writeFileSync(o.out, zip);
    console.error(`packaged ${o.pack} -> ${o.out} (${zip.length} bytes)`);
  } else {
    if (!o._[0]) throw new Error('usage: node scripts/marketplace-entry.mjs <ext.zip> --download <https url> [--homepage <url>] [--icon <url>] [--index <index.json>]\n       node scripts/marketplace-entry.mjs --pack <folder> --out <ext.zip> --download <https url> [...]');
    zip = fs.readFileSync(o._[0]);
  }
  const entry = buildEntry(zip, o);
  if (o.index) {
    const current = fs.existsSync(o.index) ? JSON.parse(fs.readFileSync(o.index, 'utf8')) : null;
    fs.writeFileSync(o.index, JSON.stringify(upsert(current, entry), null, 2) + '\n');
    console.error(`${entry.id} ${entry.version} written to ${o.index}`);
  } else {
    console.log(JSON.stringify(entry, null, 2));
  }
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(import.meta.filename)) {
  try { main(); } catch (e) { console.error(`error: ${e.message}`); process.exit(1); }
}
