// Encoding detection, decoding and encoding with byte-fidelity checks (FR-E01..E07, FR-F16).
// Runs in the main process (Node) — iconv-lite is not available in the sandboxed renderer.
import iconv from 'iconv-lite';

export const ENCODINGS = [
  ['utf8', 'UTF-8'], ['utf8bom', 'UTF-8 with BOM'], ['utf16le', 'UTF-16 LE'], ['utf16be', 'UTF-16 BE'],
  ['windows1252', 'Western (Windows 1252)'], ['iso88591', 'Western (ISO 8859-1)'], ['iso885915', 'Western (ISO 8859-15)'],
  ['windows1250', 'Central European (Windows 1250)'], ['iso88592', 'Central European (ISO 8859-2)'],
  ['windows1251', 'Cyrillic (Windows 1251)'], ['koi8r', 'Cyrillic (KOI8-R)'], ['iso88595', 'Cyrillic (ISO 8859-5)'],
  ['windows1253', 'Greek (Windows 1253)'], ['windows1254', 'Turkish (Windows 1254)'], ['windows1255', 'Hebrew (Windows 1255)'],
  ['windows1256', 'Arabic (Windows 1256)'], ['windows1257', 'Baltic (Windows 1257)'], ['windows1258', 'Vietnamese (Windows 1258)'],
  ['windows874', 'Thai (Windows 874)'], ['shiftjis', 'Japanese (Shift JIS)'], ['eucjp', 'Japanese (EUC-JP)'],
  ['gbk', 'Simplified Chinese (GBK)'], ['gb18030', 'Simplified Chinese (GB18030)'], ['big5', 'Traditional Chinese (Big5)'],
  ['euckr', 'Korean (EUC-KR)'], ['cp437', 'DOS (CP 437)'], ['cp850', 'DOS Latin 1 (CP 850)'], ['macroman', 'Mac Roman'],
];
export const encodingLabel = (id) => (ENCODINGS.find((e) => e[0] === id) || [id, id])[1];

const BOMS = { utf8bom: [0xef, 0xbb, 0xbf], utf16le: [0xff, 0xfe], utf16be: [0xfe, 0xff] };

export function isValidUtf8(buf, partial = false) {
  let i = 0; const n = buf.length;
  while (i < n) {
    const b = buf[i];
    if (b < 0x80) { i++; continue; }
    let need; if (b >= 0xc2 && b <= 0xdf) need = 1; else if (b >= 0xe0 && b <= 0xef) need = 2; else if (b >= 0xf0 && b <= 0xf4) need = 3; else return false;
    for (let k = 1; k <= need; k++) {
      if (i + k >= n) return partial; // truncated sequence: OK only for a sample of a larger file
      if ((buf[i + k] & 0xc0) !== 0x80) return false;
    }
    if (b === 0xe0 && buf[i + 1] < 0xa0) return false; if (b === 0xed && buf[i + 1] > 0x9f) return false;
    if (b === 0xf0 && buf[i + 1] < 0x90) return false; if (b === 0xf4 && buf[i + 1] > 0x8f) return false;
    i += need + 1;
  }
  return true;
}

/** Heuristic UTF-16 without BOM: many NULs on alternating positions. */
function guessUtf16(buf) {
  const n = Math.min(buf.length, 4096) & ~1; if (n < 4) return null;
  let evenNul = 0, oddNul = 0;
  for (let i = 0; i < n; i += 2) { if (buf[i] === 0) evenNul++; if (buf[i + 1] === 0) oddNul++; }
  const half = n / 2;
  if (oddNul > half * 0.4 && evenNul < half * 0.05) return 'utf16le';
  if (evenNul > half * 0.4 && oddNul < half * 0.05) return 'utf16be';
  return null;
}

/** FR-F16: binary if a NUL appears in the first 8 KB and it is not UTF-16. */
export function isBinary(buf) {
  if (bomOf(buf)) return false;
  const n = Math.min(buf.length, 8192);
  for (let i = 0; i < n; i++) if (buf[i] === 0) return !guessUtf16(buf);
  return false;
}

export function bomOf(buf) {
  for (const [id, bom] of Object.entries(BOMS)) if (bom.every((b, i) => buf[i] === b)) return id;
  return null;
}

export function detectEncoding(buf, fallback = 'windows1252', partial = false) {
  const bom = bomOf(buf); if (bom) return bom;
  const u16 = guessUtf16(buf); if (u16) return u16;
  return isValidUtf8(buf, partial) ? 'utf8' : fallback;
}

const iconvName = (id) => (id === 'utf8bom' ? 'utf8' : id);

/** Decode a Buffer. Returns {text, encoding, lossless, bom}. `bom` records whether the bytes started with a BOM
 * (CR-B04: UTF-16 detected heuristically has no BOM, and must be saved without one). */
export function decode(buf, encoding = null, fallback = 'windows1252') {
  const enc = encoding || detectEncoding(buf, fallback);
  const bom = bomOf(buf);
  const id = enc === 'utf8' && bom === 'utf8bom' ? 'utf8bom' : enc;
  const hasBom = !!(bom && BOMS[id] && bom === id);
  const body = hasBom ? buf.subarray(BOMS[id].length) : buf;
  const text = iconv.decode(body, iconvName(id), { stripBOM: false });
  const back = encode(text, id, { bom: hasBom || id === 'utf8bom' });
  return { text, encoding: id, lossless: Buffer.compare(back, buf) === 0, bom: hasBom };
}

/** Encode text. utf8bom always gets a BOM; UTF-16 gets one unless {bom:false}. */
export function encode(text, encoding, { bom = true } = {}) {
  const body = iconv.encode(text, iconvName(encoding), { addBOM: false });
  const mark = BOMS[encoding];
  return mark && (bom || encoding === 'utf8bom') ? Buffer.concat([Buffer.from(mark), body]) : body;
}

/** FR-E07: find characters that cannot be represented in an encoding. Returns up to `limit` offending chars. */
export function unrepresentable(text, encoding, limit = 10) {
  if (/^utf/.test(encoding) || encoding === 'gb18030') return [];
  const out = []; const seen = new Set();
  for (const ch of text) {
    if (ch.charCodeAt(0) < 0x80 || seen.has(ch)) continue; seen.add(ch);
    const round = iconv.decode(iconv.encode(ch, encoding), encoding);
    if (round !== ch) { out.push(ch); if (out.length >= limit) break; }
  }
  return out;
}

export const encodingExists = (id) => id === 'utf8bom' || iconv.encodingExists(id);
