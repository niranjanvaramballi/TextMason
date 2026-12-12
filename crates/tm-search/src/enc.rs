//! Encoding detection and decoding, a port of the read side of src/core/encoding.mjs (what Find in Files and the
//! Large File Viewer need: detect, decode, binary check).
use encoding_rs::Encoding;

pub fn bom_of(buf: &[u8]) -> Option<&'static str> {
    if buf.starts_with(&[0xef, 0xbb, 0xbf]) {
        Some("utf8bom")
    } else if buf.starts_with(&[0xff, 0xfe]) {
        Some("utf16le")
    } else if buf.starts_with(&[0xfe, 0xff]) {
        Some("utf16be")
    } else {
        None
    }
}

fn bom_len(id: &str) -> usize {
    match id {
        "utf8bom" => 3,
        "utf16le" | "utf16be" => 2,
        _ => 0,
    }
}

/// UTF-16 without a BOM: many NULs on alternating positions.
fn guess_utf16(buf: &[u8]) -> Option<&'static str> {
    let n = buf.len().min(4096) & !1;
    if n < 4 {
        return None;
    }
    let (mut even, mut odd) = (0usize, 0usize);
    for pair in buf[..n].chunks_exact(2) {
        even += usize::from(pair[0] == 0);
        odd += usize::from(pair[1] == 0);
    }
    let half = (n / 2) as f64;
    if odd as f64 > half * 0.4 && (even as f64) < half * 0.05 {
        Some("utf16le")
    } else if even as f64 > half * 0.4 && (odd as f64) < half * 0.05 {
        Some("utf16be")
    } else {
        None
    }
}

/// A NUL in the first 8 KB means binary unless the file is UTF-16.
pub fn is_binary(buf: &[u8]) -> bool {
    if bom_of(buf).is_some() {
        return false;
    }
    buf[..buf.len().min(8192)].contains(&0) && guess_utf16(buf).is_none()
}

fn valid_utf8(buf: &[u8], partial: bool) -> bool {
    match std::str::from_utf8(buf) {
        Ok(_) => true,
        // an incomplete sequence at the very end is fine for a sample of a larger file
        Err(e) => partial && e.error_len().is_none(),
    }
}

pub fn detect(buf: &[u8], fallback: &str, partial: bool) -> String {
    if let Some(b) = bom_of(buf) {
        return b.to_string();
    }
    if let Some(u) = guess_utf16(buf) {
        return u.to_string();
    }
    if valid_utf8(buf, partial) {
        "utf8".into()
    } else {
        fallback.to_string()
    }
}

fn label(id: &str) -> Option<&'static Encoding> {
    use encoding_rs as e;
    Some(match id {
        "windows1252" => e::WINDOWS_1252,
        "iso885915" => e::ISO_8859_15,
        "windows1250" => e::WINDOWS_1250,
        "iso88592" => e::ISO_8859_2,
        "windows1251" => e::WINDOWS_1251,
        "koi8r" => e::KOI8_R,
        "iso88595" => e::ISO_8859_5,
        "windows1253" => e::WINDOWS_1253,
        "windows1254" => e::WINDOWS_1254,
        "windows1255" => e::WINDOWS_1255,
        "windows1256" => e::WINDOWS_1256,
        "windows1257" => e::WINDOWS_1257,
        "windows1258" => e::WINDOWS_1258,
        "windows874" => e::WINDOWS_874,
        "shiftjis" => e::SHIFT_JIS,
        "eucjp" => e::EUC_JP,
        "gbk" => e::GBK,
        "gb18030" => e::GB18030,
        "big5" => e::BIG5,
        "euckr" => e::EUC_KR,
        "macroman" => e::MACINTOSH,
        "utf16le" => e::UTF_16LE,
        "utf16be" => e::UTF_16BE,
        _ => return None,
    })
}

/// Decode without BOM sniffing; the caller strips the BOM that matches the chosen encoding.
pub fn decode_as(body: &[u8], id: &str) -> String {
    match id {
        "utf8" | "utf8bom" => String::from_utf8_lossy(body).into_owned(),
        "iso88591" | "latin1" => body.iter().map(|&b| b as char).collect(),
        // DOS code pages (CP 437/850) have no encoding_rs table; Windows-1252 keeps ASCII and Latin text readable
        _ => label(id).unwrap_or(encoding_rs::WINDOWS_1252).decode_without_bom_handling(body).0.into_owned(),
    }
}

/// Detect (with `fallback` for non-UTF-8 files) and decode a whole file.
pub fn decode_file(buf: &[u8], fallback: &str) -> String {
    let id = detect(buf, fallback, false);
    let skip = if bom_of(buf) == Some(id.as_str()) { bom_len(&id) } else { 0 };
    decode_as(&buf[skip..], &id)
}

/// Decode one line of the Large File Viewer: BOM and trailing CR removed, very long lines cut.
pub fn decode_line(bytes: &[u8], enc: &str) -> String {
    let bom_id = if enc == "utf8" { "utf8bom" } else { enc };
    let skip = if bom_of(bytes) == Some(bom_id) { bom_len(bom_id) } else { 0 };
    let mut s = decode_as(&bytes[skip..], enc);
    if s.ends_with('\r') {
        s.pop();
    }
    if crate::matcher::utf16_len(&s) > 10000 {
        let cut = crate::matcher::utf16_slice(&s, 0, 10000).len();
        s.truncate(cut);
        s.push_str(" …");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection() {
        assert_eq!(detect(b"\xef\xbb\xbfhi", "x", false), "utf8bom");
        assert_eq!(detect(b"\xff\xfeh\0", "x", false), "utf16le");
        assert_eq!(detect(b"\xfe\xff\0h", "x", false), "utf16be");
        assert_eq!(detect(b"plain", "x", false), "utf8");
        assert_eq!(detect(b"caf\xe9", "windows1252", false), "windows1252");
        assert_eq!(detect(b"caf\xc3", "latin1", true), "utf8");
        assert_eq!(detect(b"caf\xc3", "latin1", false), "latin1");
        assert_eq!(detect(b"h\0i\0!\0?\0", "x", false), "utf16le");
        assert_eq!(detect(b"\0h\0i\0!\0?", "x", false), "utf16be");
        assert_eq!(detect(b"a\0b", "x", false), "utf8");
    }

    #[test]
    fn binary_check() {
        assert!(is_binary(b"TODO\0\0\x01"));
        assert!(!is_binary(b"text only"));
        assert!(!is_binary(b"\xff\xfeT\0O\0"));
        assert!(!is_binary(b"T\0O\0D\0O\0"));
        let mut late = vec![b'a'; 9000];
        late.push(0);
        assert!(!is_binary(&late));
    }

    #[test]
    fn decoding() {
        assert_eq!(decode_file(b"\xef\xbb\xbfhi", "windows1252"), "hi");
        assert_eq!(decode_file(b"\xff\xfeT\0O\0", "windows1252"), "TO");
        assert_eq!(decode_file(b"T\0O\0D\0O\0", "windows1252"), "TODO");
        assert_eq!(decode_file(b"caf\xe9", "windows1252"), "café");
        assert_eq!(decode_file(b"caf\xe9", "iso88591"), "café");
        assert_eq!(decode_file(b"\x82\xa0", "shiftjis"), "あ");
        assert_eq!(decode_file(b"caf\xe9", "cp437"), "café");
        assert_eq!(decode_file(b"bad \xff", "utf8"), "bad \u{fffd}");
    }

    #[test]
    fn lines() {
        assert_eq!(decode_line(b"abc\r", "utf8"), "abc");
        assert_eq!(decode_line(b"\xef\xbb\xbfabc", "utf8"), "abc");
        assert_eq!(decode_line(b"caf\xe9", "latin1"), "café");
        assert_eq!(decode_line(b"\xff\xfea\0", "utf16le"), "a");
        let long = "é".repeat(10005);
        let d = decode_line(long.as_bytes(), "utf8");
        assert_eq!(crate::matcher::utf16_len(&d), 10002);
        assert!(d.ends_with(" …"));
    }
}
