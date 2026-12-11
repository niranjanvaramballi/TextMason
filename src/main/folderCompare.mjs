// Folder and binary comparison services (FR-DIFF-024..026). Streams files; never loads a whole large file.
import fsp from 'node:fs/promises';
import fs from 'node:fs';
import path from 'node:path';
import crypto from 'node:crypto';
import { compareListings, compareBytes } from '../core/diff.mjs';

const SKIP = new Set(['.git', '.svn', '.hg', 'node_modules']);

/** Map(relativePath -> {size, mtime}) for every file under dir. */
export async function listTree(dir, { maxFiles = 50000, skip = SKIP } = {}) {
  const st = await fsp.stat(dir).catch(() => null);
  if (!st?.isDirectory()) throw new Error(`Not a folder: ${dir}`);
  const out = new Map(); const stack = ['']; let seen = 0;
  while (stack.length) {
    const relDir = stack.pop(); let entries;
    try { entries = await fsp.readdir(path.join(dir, relDir), { withFileTypes: true }); } catch { continue; }
    for (const e of entries) {
      if (skip.has(e.name)) continue;
      if (++seen > maxFiles * 2) throw new Error(`More than ${maxFiles * 2} entries; choose smaller folders`);
      const rel = relDir ? `${relDir}/${e.name}` : e.name;
      if (e.isDirectory()) stack.push(rel);
      else if (e.isFile()) {
        if (out.size >= maxFiles) throw new Error(`More than ${maxFiles} files; choose smaller folders`);
        const fst = await fsp.stat(path.join(dir, rel)).catch(() => null); // deleted while listing: skip
        if (fst) out.set(rel, { size: fst.size, mtime: fst.mtimeMs });
      }
    }
  }
  return out;
}

export function hashFile(file) {
  return new Promise((resolve, reject) => {
    const h = crypto.createHash('sha1'); fs.createReadStream(file).on('data', (d) => h.update(d)).on('error', reject).on('end', () => resolve(h.digest('hex')));
  });
}

/** Compare two folders: hashes only files whose sizes match (different sizes are already "modified"). */
export async function compareFolders(left, right, opts = {}) {
  const [L, R] = await Promise.all([listTree(left, opts), listTree(right, opts)]);
  for (const [rel, l] of L) {
    const r = R.get(rel);
    if (r && r.size === l.size) {
      const [a, b] = await Promise.all([hashFile(path.join(left, rel)), hashFile(path.join(right, rel))].map((p) => p.catch(() => null)));
      l.hash = a ?? 'unreadable-left'; r.hash = b ?? 'unreadable-right';
    }
  }
  const entries = compareListings(L, R);
  const counts = { same: 0, modified: 0, leftOnly: 0, rightOnly: 0 };
  for (const e of entries) counts[e.status]++;
  return { left, right, entries, counts, skipped: [...SKIP] };
}

/** Byte-by-byte comparison of two files in 1 MB chunks; reports up to maxDiffs differing offsets. */
export async function compareBinary(a, b, { maxDiffs = 1000, chunk = 1 << 20 } = {}) {
  const [sa, sb] = await Promise.all([fsp.stat(a), fsp.stat(b)]);
  const [fa, fb] = await Promise.all([fsp.open(a, 'r'), fsp.open(b, 'r')]);
  try {
    const acc = { offset: 0, diffCount: 0, diffs: [], max: maxDiffs }; const ba = Buffer.alloc(chunk); const bb = Buffer.alloc(chunk);
    const common = Math.min(sa.size, sb.size);
    while (acc.offset < common) {
      const len = Math.min(chunk, common - acc.offset);
      const [ra, rb] = await Promise.all([fa.read(ba, 0, len, acc.offset), fb.read(bb, 0, len, acc.offset)]);
      /* node:coverage ignore next */
      if (!ra.bytesRead || !rb.bytesRead) break; // file shrank while reading
      compareBytes(ba.subarray(0, ra.bytesRead), bb.subarray(0, rb.bytesRead), acc);
    }
    return { sizeA: sa.size, sizeB: sb.size, equal: sa.size === sb.size && acc.diffCount === 0, diffCount: acc.diffCount, sizeDifference: sb.size - sa.size, diffs: acc.diffs, truncated: acc.diffCount > acc.diffs.length };
  } finally { await Promise.all([fa.close(), fb.close()]); }
}
