//! Minimal ZIP reader for extension packages: stored and deflated entries only.
//! Refuses anything that could escape the target folder or exhaust the disk: absolute paths, "..", symlinks,
//! encrypted entries, ZIP64 and archives that expand beyond `max_bytes`.
use flate2::read::DeflateDecoder;
use regex::Regex;
use std::collections::HashSet;
use std::io::Read;
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

pub const MAX_EXTENSION_BYTES: u64 = 100 * 1024 * 1024;
const EOCD: u32 = 0x0605_4b50;
const CEN: u32 = 0x0201_4b50;
const LOC: u32 = 0x0403_4b50;

#[derive(Debug)]
pub struct Entry {
    pub path: String,
    pub dir: bool,
    pub data: Vec<u8>,
}

static RESERVED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³]|conin\$|conout\$)$").expect("static pattern"));

/// Megabytes as the messages print them ("100 MB").
pub fn mb(bytes: u64) -> String {
    format!("{}", bytes as f64 / 1_048_576.0)
}

/// Normalised forward-slash path for a ZIP entry name; an error when the name is unsafe on any platform.
pub fn safe_entry_path(name: &str) -> Result<String, String> {
    let invalid = || format!("invalid entry name: {}", serde_json::Value::String(name.into()));
    if name.is_empty() || name.chars().any(|c| c <= '\u{1f}') {
        return Err(invalid());
    }
    let p = name.replace('\\', "/");
    let b = p.as_bytes();
    if p.starts_with('/') || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
        return Err(format!("absolute path in archive: {name}"));
    }
    let parts: Vec<&str> = p.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    if parts.contains(&"..") {
        return Err(format!("path traversal in archive: {name}"));
    }
    if parts.is_empty() {
        return Err(invalid());
    }
    for part in &parts {
        if part.chars().any(|c| "<>:\"|?*".contains(c)) {
            // ":" also covers NTFS alternate data streams
            return Err(format!("character not allowed in file names ({part}): {name}"));
        }
        if part.ends_with('.') || part.ends_with(' ') {
            return Err(format!("file names may not end with a dot or space: {name}"));
        }
        if RESERVED.is_match(part.split('.').next().unwrap_or("").trim_end()) {
            return Err(format!("reserved device name: {name}"));
        }
    }
    Ok(parts.join("/"))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn find_end(buf: &[u8]) -> Result<usize, String> {
    let last = buf.len() - 22;
    let first = last.saturating_sub(0xffff);
    (first..=last).rev().find(|&i| u32_at(buf, i) == Some(EOCD)).ok_or_else(|| "not a ZIP archive (no end of central directory)".to_string())
}

fn inflate(comp: &[u8], usize_: usize, raw: &str) -> Result<Vec<u8>, String> {
    // The declared size bounds the output, so a lying header cannot inflate into a bomb.
    let limit = usize_.max(1);
    let mut out = Vec::with_capacity(limit.min(1 << 20));
    DeflateDecoder::new(comp)
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("cannot inflate {raw}: {e}"))?;
    if out.len() > limit {
        return Err(format!("cannot inflate {raw}: Cannot create a Buffer larger than {limit} bytes"));
    }
    Ok(out)
}

/// Reads every entry; `data` is empty for directories.
pub fn read_zip(buf: &[u8], max_bytes: u64) -> Result<Vec<Entry>, String> {
    if buf.len() as u64 > max_bytes {
        return Err(format!("archive is larger than {} MB", mb(max_bytes)));
    }
    if buf.len() < 22 {
        return Err("not a ZIP archive (too small)".into());
    }
    let end = find_end(buf)?;
    let corrupt = || "corrupt central directory".to_string();
    let count = u16_at(buf, end + 10).ok_or_else(corrupt)?;
    let mut off = u32_at(buf, end + 16).ok_or_else(corrupt)? as usize;
    if count == 0xffff || off == 0xffff_ffff {
        return Err("ZIP64 archives are not supported".into());
    }
    let mut entries = vec![];
    let (mut files, mut dirs, mut explicit_dirs): (HashSet<String>, HashSet<String>, HashSet<String>) = Default::default();
    let mut total: u64 = 0;
    for _ in 0..count {
        if off.saturating_add(46) > buf.len() || u32_at(buf, off) != Some(CEN) {
            return Err(corrupt());
        }
        let field16 = |at: usize| u16_at(buf, off + at).ok_or_else(corrupt);
        let field32 = |at: usize| u32_at(buf, off + at).ok_or_else(corrupt);
        let made_by = field16(4)? >> 8;
        let flags = field16(8)?;
        let method = field16(10)?;
        let crc = field32(16)?;
        let csize = field32(20)? as usize;
        let usize_ = field32(24)? as usize;
        let (nlen, xlen, clen) = (field16(28)? as usize, field16(30)? as usize, field16(32)? as usize);
        let attr = field32(38)?;
        let local = field32(42)? as usize;
        let name_bytes = buf.get(off + 46..(off + 46 + nlen).min(buf.len())).unwrap_or(&[]);
        let raw = if flags & 0x800 != 0 { String::from_utf8_lossy(name_bytes).into_owned() } else { name_bytes.iter().map(|&b| b as char).collect() };
        off += 46 + nlen + xlen + clen;
        let path = safe_entry_path(&raw)?;
        let dir = raw.ends_with('/') || raw.ends_with('\\');
        if made_by == 3 && ((attr >> 16) & 0o170000) == 0o120000 {
            return Err(format!("symbolic link in archive: {raw}"));
        }
        if flags & 1 != 0 {
            return Err(format!("encrypted entry: {raw}"));
        }
        // names that differ only in case or Unicode normalisation are the same file on Windows and macOS
        let key = path.nfc().collect::<String>().to_lowercase();
        let parts: Vec<&str> = key.split('/').collect();
        for k in 1..parts.len() {
            let up = parts[..k].join("/");
            if files.contains(&up) {
                return Err(format!("\"{up}\" is both a file and a folder"));
            }
            dirs.insert(up);
        }
        if files.contains(&key) || (if dir { explicit_dirs.contains(&key) } else { dirs.contains(&key) }) {
            return Err(if files.contains(&key) || dir { format!("duplicate entry: {raw}") } else { format!("\"{raw}\" is both a file and a folder") });
        }
        if dir {
            explicit_dirs.insert(key.clone());
            dirs.insert(key);
            entries.push(Entry { path, dir: true, data: vec![] });
            continue;
        }
        files.insert(key);
        total += usize_ as u64;
        if total > max_bytes {
            return Err(format!("archive expands to more than {} MB", mb(max_bytes)));
        }
        if local + 30 > buf.len() || u32_at(buf, local) != Some(LOC) {
            return Err(format!("corrupt local header: {raw}"));
        }
        let start = local + 30 + u16_at(buf, local + 26).ok_or_else(corrupt)? as usize + u16_at(buf, local + 28).ok_or_else(corrupt)? as usize;
        let comp = buf.get(start..start.saturating_add(csize)).ok_or_else(|| format!("truncated entry: {raw}"))?;
        let data = match method {
            0 => comp.to_vec(),
            8 => inflate(comp, usize_, &raw)?,
            m => return Err(format!("unsupported compression method {m}: {raw}")),
        };
        if data.len() != usize_ || crc32fast::hash(&data) != crc {
            return Err(format!("checksum mismatch: {raw}"));
        }
        entries.push(Entry { path, dir: false, data });
    }
    Ok(entries)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::{write::DeflateEncoder, Compression};
    use std::io::Write;

    #[derive(Default, Clone)]
    pub struct Z {
        pub name: String,
        pub data: Vec<u8>,
        pub method: Option<u16>,
        pub symlink: bool,
        pub encrypted: bool,
        pub crc: Option<u32>,
        pub size: Option<u32>,
    }

    pub fn z(name: &str, data: &str) -> Z {
        Z { name: name.into(), data: data.as_bytes().to_vec(), ..Default::default() }
    }

    /// Builds a ZIP in memory the way the JavaScript tests do.
    pub fn make_zip(entries: &[Z], zip64: bool) -> Vec<u8> {
        let (mut locals, mut cens, mut off) = (vec![], vec![], 0usize);
        for e in entries {
            let method = e.method.unwrap_or(8);
            let comp = if method == 8 {
                let mut enc = DeflateEncoder::new(vec![], Compression::default());
                enc.write_all(&e.data).unwrap();
                enc.finish().unwrap()
            } else {
                e.data.clone()
            };
            let crc = e.crc.unwrap_or_else(|| crc32fast::hash(&e.data));
            let size = e.size.unwrap_or(e.data.len() as u32);
            let flags: u16 = 0x800 | u16::from(e.encrypted);
            let mut lh = vec![0u8; 30];
            lh[0..4].copy_from_slice(&LOC.to_le_bytes());
            lh[4..6].copy_from_slice(&20u16.to_le_bytes());
            lh[6..8].copy_from_slice(&flags.to_le_bytes());
            lh[8..10].copy_from_slice(&method.to_le_bytes());
            lh[14..18].copy_from_slice(&crc.to_le_bytes());
            lh[18..22].copy_from_slice(&(comp.len() as u32).to_le_bytes());
            lh[22..26].copy_from_slice(&size.to_le_bytes());
            lh[26..28].copy_from_slice(&(e.name.len() as u16).to_le_bytes());
            let mut ch = vec![0u8; 46];
            ch[0..4].copy_from_slice(&CEN.to_le_bytes());
            ch[4..6].copy_from_slice(&((3u16 << 8) | 20).to_le_bytes());
            ch[6..8].copy_from_slice(&20u16.to_le_bytes());
            ch[8..10].copy_from_slice(&flags.to_le_bytes());
            ch[10..12].copy_from_slice(&method.to_le_bytes());
            ch[16..20].copy_from_slice(&crc.to_le_bytes());
            ch[20..24].copy_from_slice(&(comp.len() as u32).to_le_bytes());
            ch[24..28].copy_from_slice(&size.to_le_bytes());
            ch[28..30].copy_from_slice(&(e.name.len() as u16).to_le_bytes());
            let mode: u32 = if e.symlink { 0o120777 } else { 0o100644 };
            ch[38..42].copy_from_slice(&(mode << 16).to_le_bytes());
            ch[42..46].copy_from_slice(&(off as u32).to_le_bytes());
            off += 30 + e.name.len() + comp.len();
            locals.extend([lh, e.name.as_bytes().to_vec(), comp]);
            cens.extend([ch, e.name.as_bytes().to_vec()]);
        }
        let cd: Vec<u8> = cens.concat();
        let mut end = vec![0u8; 22];
        end[0..4].copy_from_slice(&EOCD.to_le_bytes());
        end[8..10].copy_from_slice(&(entries.len() as u16).to_le_bytes());
        end[10..12].copy_from_slice(&(if zip64 { 0xffffu16 } else { entries.len() as u16 }).to_le_bytes());
        end[12..16].copy_from_slice(&(cd.len() as u32).to_le_bytes());
        end[16..20].copy_from_slice(&(off as u32).to_le_bytes());
        [locals.concat(), cd, end].concat()
    }

    fn read(entries: &[Z]) -> Result<Vec<Entry>, String> {
        read_zip(&make_zip(entries, false), MAX_EXTENSION_BYTES)
    }
    fn bad(entries: &[Z], frag: &str) {
        let e = read(entries).expect_err(frag);
        assert!(e.contains(frag), "{e} should contain {frag}");
    }

    #[test]
    fn reads_stored_and_deflated_entries_directories_and_backslashes() {
        let mut stored = z("pkg/package.json", "{\"a\":1}");
        stored.method = Some(0);
        let e = read(&[z("pkg/", ""), stored, z("pkg/src\\main.js", &"x".repeat(5000)), z("empty.txt", "")]).unwrap();
        let shape: Vec<(String, bool)> = e.iter().map(|x| (x.path.clone(), x.dir)).collect();
        assert_eq!(shape, [("pkg".to_string(), true), ("pkg/package.json".into(), false), ("pkg/src/main.js".into(), false), ("empty.txt".into(), false)]);
        assert_eq!(e[1].data, b"{\"a\":1}");
        assert_eq!(e[2].data.len(), 5000);
        let mut latin = make_zip(&[z("a.txt", "x")], false);
        let at = latin.len() - 22 - 46 - 5 + 8;
        latin[at] = 0;
        latin[at + 1] = 0;
        assert_eq!(read_zip(&latin, MAX_EXTENSION_BYTES).unwrap()[0].path, "a.txt");
    }

    #[test]
    fn rejects_traversal_absolute_paths_symlinks_bombs_and_corrupt_archives() {
        bad(&[z("../evil.txt", "x")], "path traversal");
        bad(&[z("a/../../evil.txt", "x")], "path traversal");
        bad(&[z("..\\evil.txt", "x")], "path traversal");
        bad(&[z("/etc/passwd", "x")], "absolute path");
        bad(&[z("C:/Windows/x.dll", "x")], "absolute path");
        bad(&[z("\\\\server\\share\\x", "x")], "absolute path");
        let mut link = z("link", "/etc/passwd");
        link.symlink = true;
        bad(&[link], "symbolic link");
        let mut enc = z("a.txt", "x");
        enc.encrypted = true;
        bad(&[enc], "encrypted");
        bad(&[z("A.txt", "x"), z("a.txt", "y")], "duplicate entry");
        let mut m12 = z("a.txt", "x");
        m12.method = Some(12);
        bad(&[m12], "unsupported compression method 12");
        let mut crc = z("a.txt", "hello");
        crc.crc = Some(1);
        bad(&[crc], "checksum mismatch");
        let big = Z { name: "big.bin".into(), data: vec![0; 2048], ..Default::default() };
        assert!(read_zip(&make_zip(&[big], false), 1024).unwrap_err().contains("expands to more than"));
        let liar = Z { name: "liar.bin".into(), data: vec![0; 4096], size: Some(10), ..Default::default() };
        bad(&[liar], "cannot inflate");
        assert!(read_zip(&make_zip(&[z("a.txt", "x")], true), MAX_EXTENSION_BYTES).unwrap_err().contains("ZIP64"));
        bad(&[z("./", "")], "invalid entry name");
        bad(&[z("file.txt:secret", "x")], "character not allowed");
        for n in ["CON", "aux.txt", "sub/Nul", "com1.js", "LPT9.md", "prn .txt"] {
            bad(&[z(n, "x")], "reserved device name");
        }
        for n in ["trail.", "trail ", "dir./x"] {
            bad(&[z(n, "x")], "may not end with a dot or space");
        }
        for n in ["a<b", "a>b", "a\"b", "a|b", "a?b", "a*b"] {
            bad(&[z(n, "x")], "character not allowed");
        }
        bad(&[z("a\u{1}b", "x")], "invalid entry name");
        bad(&[z("caf\u{e9}.txt", "x"), z("cafe\u{301}.txt", "y")], "duplicate entry");
        bad(&[z("a", "x"), z("a/b", "y")], "\"a\" is both a file and a folder");
        bad(&[z("a/b", "y"), z("A", "x")], "is both a file and a folder");
        bad(&[z("d/", ""), z("d/", "")], "duplicate entry");
        bad(&[z("f", "x"), z("f/", "")], "duplicate entry");
        let ok = read(&[z("conx.txt", "x"), z("d/", ""), z("d/e.txt", "y"), z("com10", "z")]).unwrap();
        assert_eq!(ok.iter().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["conx.txt", "d", "d/e.txt", "com10"]);
        assert!(read_zip(&[0; 30], MAX_EXTENSION_BYTES).unwrap_err().contains("no end of central directory"));
        assert!(read_zip(&[0; 5], MAX_EXTENSION_BYTES).unwrap_err().contains("too small"));
        assert!(read_zip(&[0; 2000], 1000).unwrap_err().contains("larger than"));
        let good = make_zip(&[z("a.txt", "hello")], false);
        let cd_off = u32::from_le_bytes(good[good.len() - 6..good.len() - 2].try_into().unwrap()) as usize;
        let mut broken = good.clone();
        broken[cd_off..cd_off + 4].copy_from_slice(&0u32.to_le_bytes());
        assert!(read_zip(&broken, MAX_EXTENSION_BYTES).unwrap_err().contains("corrupt central directory"));
        let mut bad_local = good.clone();
        bad_local[0..4].copy_from_slice(&0u32.to_le_bytes());
        assert!(read_zip(&bad_local, MAX_EXTENSION_BYTES).unwrap_err().contains("corrupt local header"));
        let mut truncated = good.clone();
        truncated[cd_off + 20..cd_off + 24].copy_from_slice(&9999u32.to_le_bytes());
        assert!(read_zip(&truncated, MAX_EXTENSION_BYTES).unwrap_err().contains("truncated entry"));
        assert_eq!(safe_entry_path("a\0b").unwrap_err(), "invalid entry name: \"a\\u0000b\"");
        assert!(safe_entry_path("").unwrap_err().contains("invalid entry name"));
        assert_eq!(mb(MAX_EXTENSION_BYTES), "100");
        let garbage_deflate = Z { name: "g".into(), data: b"\xff\xff\xff\xff".to_vec(), method: Some(0), ..Default::default() };
        let mut g = make_zip(&[garbage_deflate], false);
        let cd = u32::from_le_bytes(g[g.len() - 6..g.len() - 2].try_into().unwrap()) as usize;
        g[cd + 10] = 8;
        assert!(read_zip(&g, MAX_EXTENSION_BYTES).is_err());
    }
}
