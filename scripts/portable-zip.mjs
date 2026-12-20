// Builds the portable Windows version: a .zip with textmason.exe, the `portable` marker (which makes the app keep its
// settings in a `data` folder beside the executable) and a short README.txt. No installer, no admin rights, no registry.
// Usage: node scripts/portable-zip.mjs <textmason.exe> <output.zip>
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

const version = () => JSON.parse(fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'package.json'), 'utf8')).version;

export const readme = (v) => `TextMason ${v} - portable version for Windows 10/11 (64-bit)

Start: double-click textmason.exe. Nothing is installed and no admin rights are needed.

Settings, recent files, extensions and unsaved work are kept in the "data" folder
next to textmason.exe (created on first start), so the whole folder can live on a
USB stick or in any folder you like. Keep the file named "portable" next to
textmason.exe: without it TextMason uses the normal per-user settings folder.

TextMason uses Microsoft Edge WebView2, which Windows 11 and up-to-date Windows 10
already have. If TextMason does not start, install the WebView2 Runtime from
https://developer.microsoft.com/microsoft-edge/webview2/

Windows may show "Windows protected your PC" because this build is not code-signed:
click More info, then Run anyway.

Remove: close TextMason and delete the folder.
`;

const DOS_DATE = (d) => ({ time: (d.getHours() << 11) | (d.getMinutes() << 5) | (d.getSeconds() >> 1), date: ((d.getFullYear() - 1980) << 9) | ((d.getMonth() + 1) << 5) | d.getDate() });

/** A standard .zip (deflate, UTF-8 names) from [{ name, data }]. */
export function zip(entries, when = new Date()) {
  const { time, date } = DOS_DATE(when);
  const locals = []; const central = []; let offset = 0;
  for (const { name, data } of entries) {
    const n = Buffer.from(name, 'utf8'); const packed = zlib.deflateRawSync(data, { level: 9 }); const crc = zlib.crc32(data);
    const head = (sig, size) => { const b = Buffer.alloc(size); b.writeUInt32LE(sig, 0); return b; };
    const lh = head(0x04034b50, 30);
    lh.writeUInt16LE(20, 4); lh.writeUInt16LE(0x800, 6); lh.writeUInt16LE(8, 8); lh.writeUInt16LE(time, 10); lh.writeUInt16LE(date, 12);
    lh.writeUInt32LE(crc, 14); lh.writeUInt32LE(packed.length, 18); lh.writeUInt32LE(data.length, 22); lh.writeUInt16LE(n.length, 26);
    const ch = head(0x02014b50, 46);
    ch.writeUInt16LE(20, 4); ch.writeUInt16LE(20, 6); ch.writeUInt16LE(0x800, 8); ch.writeUInt16LE(8, 10); ch.writeUInt16LE(time, 12); ch.writeUInt16LE(date, 14);
    ch.writeUInt32LE(crc, 16); ch.writeUInt32LE(packed.length, 20); ch.writeUInt32LE(data.length, 24); ch.writeUInt16LE(n.length, 28); ch.writeUInt32LE(offset, 42);
    locals.push(lh, n, packed); central.push(ch, n); offset += 30 + n.length + packed.length;
  }
  const cd = Buffer.concat(central); const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0); end.writeUInt16LE(entries.length, 8); end.writeUInt16LE(entries.length, 10); end.writeUInt32LE(cd.length, 12); end.writeUInt32LE(offset, 16);
  return Buffer.concat([...locals, cd, end]);
}

export function portableEntries(exeBytes, v) {
  return [
    { name: 'textmason.exe', data: exeBytes },
    { name: 'portable', data: Buffer.from('This file makes TextMason portable: settings are kept in the "data" folder next to textmason.exe.\r\n') },
    { name: 'README.txt', data: Buffer.from(readme(v).replace(/\r?\n/g, '\r\n')) },
  ];
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [exe, out] = process.argv.slice(2);
  if (!exe || !out) { console.error('usage: node scripts/portable-zip.mjs <textmason.exe> <output.zip>'); process.exit(2); }
  fs.mkdirSync(path.dirname(path.resolve(out)), { recursive: true });
  fs.writeFileSync(out, zip(portableEntries(fs.readFileSync(exe), version())));
  console.log(`portable: ${out} (${(fs.statSync(out).size / 1048576).toFixed(1)} MB)`);
}
