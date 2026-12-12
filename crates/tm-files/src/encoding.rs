//! Encoding detection, decoding and encoding with byte-fidelity checks (port of src/core/encoding.mjs).
//! The 28 encoding ids are the ones the UI offers; everything not in `encoding_rs` is a small table here.
use encoding_rs::Encoding;

#[derive(Clone, Copy)]
pub enum Codec {
    Utf8,
    Utf16Le,
    Utf16Be,
    Rs(&'static Encoding),
    /// ISO 8859-1: encoding_rs follows the web and maps this label to windows-1252, so it is done by hand.
    Latin1,
    /// DOS code pages: the 128 characters of bytes 0x80..=0xFF.
    Table(&'static str),
}

const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";
const CP850: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜø£Ø×ƒáíóúñÑªº¿®¬½¼¡«»░▒▓│┤ÁÂÀ©╣║╗╝¢¥┐└┴┬├─┼ãÃ╚╔╩╦╠═╬¤ðÐÊËÈıÍÎÏ┘┌█▄¦Ì▀ÓßÔÒõÕµþÞÚÛÙýÝ¯´\u{ad}±‗¾¶§÷¸°¨·¹³²■\u{a0}";

/// The ids the UI uses (`utf8bom` is UTF-8 plus a BOM and shares the UTF-8 codec).
pub fn codec(id: &str) -> Option<Codec> {
    use encoding_rs as e;
    Some(match id {
        "utf8" | "utf8bom" => Codec::Utf8,
        "utf16le" => Codec::Utf16Le,
        "utf16be" => Codec::Utf16Be,
        "iso88591" => Codec::Latin1,
        "cp437" => Codec::Table(CP437),
        "cp850" => Codec::Table(CP850),
        "windows1252" => Codec::Rs(e::WINDOWS_1252),
        "iso885915" => Codec::Rs(e::ISO_8859_15),
        "windows1250" => Codec::Rs(e::WINDOWS_1250),
        "iso88592" => Codec::Rs(e::ISO_8859_2),
        "windows1251" => Codec::Rs(e::WINDOWS_1251),
        "koi8r" => Codec::Rs(e::KOI8_R),
        "iso88595" => Codec::Rs(e::ISO_8859_5),
        "windows1253" => Codec::Rs(e::WINDOWS_1253),
        "windows1254" => Codec::Rs(e::WINDOWS_1254),
        "windows1255" => Codec::Rs(e::WINDOWS_1255),
        "windows1256" => Codec::Rs(e::WINDOWS_1256),
        "windows1257" => Codec::Rs(e::WINDOWS_1257),
        "windows1258" => Codec::Rs(e::WINDOWS_1258),
        "windows874" => Codec::Rs(e::WINDOWS_874),
        "shiftjis" => Codec::Rs(e::SHIFT_JIS),
        "eucjp" => Codec::Rs(e::EUC_JP),
        "gbk" => Codec::Rs(e::GBK),
        "gb18030" => Codec::Rs(e::GB18030),
        "big5" => Codec::Rs(e::BIG5),
        "euckr" => Codec::Rs(e::EUC_KR),
        "macroman" => Codec::Rs(e::MACINTOSH),
        _ => return None,
    })
}

fn codec_or_err(id: &str) -> Result<Codec, String> {
    codec(id).ok_or_else(|| format!("Encoding not recognized: '{id}'"))
}

#[cfg(test)]
pub fn is_known(id: &str) -> bool {
    codec(id).is_some()
}

impl Codec {
    pub fn decode(self, bytes: &[u8]) -> String {
        match self {
            Codec::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Codec::Utf16Le => encoding_rs::UTF_16LE.decode_without_bom_handling(bytes).0.into_owned(),
            Codec::Utf16Be => encoding_rs::UTF_16BE.decode_without_bom_handling(bytes).0.into_owned(),
            Codec::Rs(e) => e.decode_without_bom_handling(bytes).0.into_owned(),
            Codec::Latin1 => bytes.iter().map(|&b| b as char).collect(),
            Codec::Table(t) => {
                let hi: Vec<char> = t.chars().collect();
                bytes.iter().map(|&b| if b < 0x80 { b as char } else { hi[(b - 0x80) as usize] }).collect()
            }
        }
    }

    /// Encode a single character; None when the code page cannot represent it.
    fn encode_char(self, c: char) -> Option<Vec<u8>> {
        match self {
            Codec::Utf8 => Some(c.to_string().into_bytes()),
            Codec::Utf16Le => Some(utf16_bytes(c.to_string().encode_utf16(), false)),
            Codec::Utf16Be => Some(utf16_bytes(c.to_string().encode_utf16(), true)),
            Codec::Rs(e) => {
                let mut buf = [0u8; 4];
                let (out, _, bad) = e.encode(c.encode_utf8(&mut buf));
                (!bad).then(|| out.into_owned())
            }
            Codec::Latin1 => u8::try_from(c as u32).ok().map(|b| vec![b]),
            Codec::Table(t) => {
                if c.is_ascii() {
                    return Some(vec![c as u8]);
                }
                t.chars().position(|x| x == c).map(|i| vec![0x80 + i as u8])
            }
        }
    }

    /// Encode text; characters the code page lacks become `?` (what iconv does).
    pub fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Codec::Utf8 => text.as_bytes().to_vec(),
            Codec::Utf16Le => utf16_bytes(text.encode_utf16(), false),
            Codec::Utf16Be => utf16_bytes(text.encode_utf16(), true),
            Codec::Rs(e) => {
                let (out, _, bad) = e.encode(text);
                if !bad {
                    return out.into_owned();
                }
                let fixed: String = text.chars().map(|c| if self.encode_char(c).is_some() { c } else { '?' }).collect();
                e.encode(&fixed).0.into_owned()
            }
            Codec::Latin1 | Codec::Table(_) => {
                let mut out = Vec::with_capacity(text.len());
                for c in text.chars() {
                    match self.encode_char(c) {
                        Some(b) => out.extend(b),
                        None => out.push(b'?'),
                    }
                }
                out
            }
        }
    }
}

fn utf16_bytes(units: impl Iterator<Item = u16>, big_endian: bool) -> Vec<u8> {
    units.flat_map(|u| if big_endian { u.to_be_bytes() } else { u.to_le_bytes() }).collect()
}

const BOM_UTF8: &[u8] = &[0xef, 0xbb, 0xbf];
const BOM_LE: &[u8] = &[0xff, 0xfe];
const BOM_BE: &[u8] = &[0xfe, 0xff];

fn bom_bytes(id: &str) -> Option<&'static [u8]> {
    match id {
        "utf8bom" => Some(BOM_UTF8),
        "utf16le" => Some(BOM_LE),
        "utf16be" => Some(BOM_BE),
        _ => None,
    }
}

pub fn bom_of(buf: &[u8]) -> Option<&'static str> {
    ["utf8bom", "utf16le", "utf16be"].into_iter().find(|id| bom_bytes(id).is_some_and(|b| buf.starts_with(b)))
}

/// UTF-16 without BOM: many NULs on alternating positions.
fn guess_utf16(buf: &[u8]) -> Option<&'static str> {
    let n = buf.len().min(4096) & !1;
    if n < 4 {
        return None;
    }
    let (mut even, mut odd) = (0usize, 0usize);
    for pair in buf[..n].chunks(2) {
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

/// Binary if a NUL appears in the first 8 KB and the data is not UTF-16.
pub fn is_binary(buf: &[u8]) -> bool {
    if bom_of(buf).is_some() {
        return false;
    }
    buf[..buf.len().min(8192)].contains(&0) && guess_utf16(buf).is_none()
}

pub fn detect_encoding(buf: &[u8], fallback: &str) -> String {
    if let Some(b) = bom_of(buf) {
        return b.into();
    }
    if let Some(u) = guess_utf16(buf) {
        return u.into();
    }
    // std's UTF-8 validation rejects exactly what the JS validator rejected (overlongs, surrogates, > U+10FFFF).
    if std::str::from_utf8(buf).is_ok() { "utf8".into() } else { fallback.into() }
}

#[derive(Debug)]
pub struct Decoded {
    pub text: String,
    pub encoding: String,
    pub lossless: bool,
    pub bom: bool,
}

/// Decode bytes. `bom` records whether the bytes started with the BOM of the chosen encoding, so heuristic
/// BOM-less UTF-16 is saved back without one.
pub fn decode(buf: &[u8], encoding: Option<&str>, fallback: &str) -> Result<Decoded, String> {
    let enc = match encoding {
        Some(e) if !e.is_empty() => e.to_string(),
        _ => detect_encoding(buf, fallback),
    };
    let bom = bom_of(buf);
    let id = if enc == "utf8" && bom == Some("utf8bom") { "utf8bom".to_string() } else { enc };
    let has_bom = bom.is_some() && bom == bom_bytes(&id).map(|_| id.as_str());
    let body = if has_bom { &buf[bom_bytes(&id).map_or(0, <[u8]>::len)..] } else { buf };
    let text = codec_or_err(&id)?.decode(body);
    let back = encode(&text, &id, has_bom || id == "utf8bom")?;
    Ok(Decoded { lossless: back == buf, text, encoding: id, bom: has_bom })
}

/// Encode text. `utf8bom` always gets a BOM; UTF-16 gets one when `bom` is set.
pub fn encode(text: &str, encoding: &str, bom: bool) -> Result<Vec<u8>, String> {
    let body = codec_or_err(encoding)?.encode(text);
    Ok(match bom_bytes(encoding) {
        Some(mark) if bom || encoding == "utf8bom" => [mark, &body].concat(),
        _ => body,
    })
}

/// Characters that cannot survive a round trip through the encoding (at most `limit`).
pub fn unrepresentable(text: &str, encoding: &str, limit: usize) -> Result<Vec<char>, String> {
    let codec = codec_or_err(encoding)?;
    if encoding.starts_with("utf") || encoding == "gb18030" {
        return Ok(vec![]);
    }
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    for c in text.chars() {
        if c.is_ascii() || !seen.insert(c) {
            continue;
        }
        let ok = codec.encode_char(c).is_some_and(|b| codec.decode(&b).chars().eq(std::iter::once(c)));
        if !ok {
            out.push(c);
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 28] = [
        "utf8", "utf8bom", "utf16le", "utf16be", "windows1252", "iso88591", "iso885915", "windows1250", "iso88592", "windows1251", "koi8r", "iso88595",
        "windows1253", "windows1254", "windows1255", "windows1256", "windows1257", "windows1258", "windows874", "shiftjis", "eucjp", "gbk", "gb18030",
        "big5", "euckr", "cp437", "cp850", "macroman",
    ];

    #[test]
    fn all_28_encodings_exist_and_unknown_does_not() {
        for id in ALL {
            assert!(is_known(id), "{id}");
        }
        assert!(!is_known("nope"));
        assert!(decode(b"x", Some("nope"), "windows1252").unwrap_err().contains("not recognized"));
        assert!(encode("x", "nope", true).is_err());
        assert!(unrepresentable("x", "nope", 3).is_err());
    }

    #[test]
    fn utf16_le_bom_round_trips_byte_identical() {
        let buf = encode("Hello ✓\r\n", "utf16le", true).unwrap();
        assert_eq!(detect_encoding(&buf, "windows1252"), "utf16le");
        let d = decode(&buf, None, "windows1252").unwrap();
        assert_eq!((d.text.as_str(), d.lossless, d.bom), ("Hello ✓\r\n", true, true));
        assert_eq!(encode(&d.text, &d.encoding, d.bom).unwrap(), buf);
    }

    #[test]
    fn windows_1252_and_utf8_bom() {
        let d = decode(&[0x63, 0x61, 0x66, 0xe9], None, "windows1252").unwrap();
        assert_eq!((d.encoding.as_str(), d.text.as_str(), d.lossless), ("windows1252", "café", true));
        let d = decode(&[0xef, 0xbb, 0xbf, 0x41], None, "windows1252").unwrap();
        assert_eq!((d.encoding.as_str(), d.text.as_str(), d.lossless, d.bom), ("utf8bom", "A", true, true));
        let d = decode(&[0xef, 0xbb, 0xbf, 0x41], Some("utf8"), "windows1252").unwrap();
        assert_eq!(d.encoding, "utf8bom");
        assert_eq!(decode("日本語".as_bytes(), None, "windows1252").unwrap().encoding, "utf8");
    }

    #[test]
    fn undecodable_bytes_are_flagged_lossy() {
        let d = decode(&[0x41, 0xff, 0x42], Some("utf8"), "windows1252").unwrap();
        assert!(!d.lossless);
        assert!(d.text.contains('\u{fffd}'));
        // 0x81 is undefined in windows-1252 but keeps its C1 meaning, as iconv-lite does.
        assert!(decode(&[0x41, 0x81, 0x42], Some("windows1252"), "x").unwrap().lossless);
    }

    #[test]
    fn utf16_detection_without_bom_and_big_endian() {
        let le: Vec<u8> = "hi there!".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = "hi there!".encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(detect_encoding(&le, "windows1252"), "utf16le");
        assert_eq!(detect_encoding(&be, "windows1252"), "utf16be");
        assert!(!is_binary(&le));
        let d = decode(&le, None, "windows1252").unwrap();
        assert!(!d.bom && d.lossless && d.text == "hi there!");
        let bebom = encode("Hé", "utf16be", true).unwrap();
        assert_eq!(&bebom[..2], &[0xfe, 0xff]);
        assert_eq!(decode(&bebom, None, "windows1252").unwrap().text, "Hé");
        assert_eq!(encode("hé", "utf16le", true).unwrap(), vec![0xff, 0xfe, 0x68, 0, 0xe9, 0]);
        assert_eq!(encode("hé", "utf16le", false).unwrap(), vec![0x68, 0, 0xe9, 0]);
    }

    #[test]
    fn utf8_validation_rejects_overlong_surrogates_and_truncation() {
        for bad in [&[0xe2u8, 0x82][..], &[0xc0, 0x80], &[0xe0, 0x80, 0x80], &[0xed, 0xa0, 0x80], &[0xf0, 0x80, 0x80, 0x80], &[0xf4, 0x90, 0x80, 0x80], &[0xff], &[0xc3, 0x28]] {
            assert_eq!(detect_encoding(bad, "windows1252"), "windows1252", "{bad:?}");
        }
        assert_eq!(detect_encoding("😀".as_bytes(), "x"), "utf8");
        assert_eq!(detect_encoding(&[0x41, 0], "x"), "utf8");
    }

    #[test]
    fn binary_detection() {
        assert!(is_binary(&[0x50, 0x4b, 0x03, 0x04, 0x00, 0x00, 0x13, 0x00]));
        assert!(!is_binary(&[0xef, 0xbb, 0xbf, 0]));
        assert!(!is_binary(b"plain text"));
        assert!(!is_binary(&encode("abc", "utf16le", true).unwrap()));
    }

    #[test]
    fn unrepresentable_characters() {
        assert_eq!(unrepresentable("café ✓ 日", "windows1252", 10).unwrap(), vec!['✓', '日']);
        assert_eq!(unrepresentable("✓✓✓", "windows1252", 1).unwrap(), vec!['✓']);
        assert!(unrepresentable("✓", "utf16le", 10).unwrap().is_empty());
        assert!(unrepresentable("日✓", "gb18030", 10).unwrap().is_empty());
        assert_eq!(unrepresentable("é€", "iso88591", 10).unwrap(), vec!['€']);
        assert_eq!(unrepresentable("é€", "cp437", 10).unwrap(), vec!['€']);
        assert!(unrepresentable("日本語", "shiftjis", 10).unwrap().is_empty());
    }

    #[test]
    fn unmappable_characters_become_question_marks() {
        assert_eq!(encode("a✓", "windows1252", true).unwrap(), b"a?");
        assert_eq!(encode("a✓é", "iso88591", true).unwrap(), vec![b'a', b'?', 0xe9]);
        assert_eq!(encode("a✓é", "cp850", true).unwrap(), vec![b'a', b'?', 0x82]);
    }

    #[test]
    fn single_and_multi_byte_code_pages_round_trip() {
        assert_eq!(decode(&[0x63, 0x61, 0x66, 0xe9], Some("iso88591"), "x").unwrap().text, "café");
        assert_eq!(decode(&[0x80, 0xe1], Some("cp437"), "x").unwrap().text, "Çß");
        assert_eq!(decode(&[0x9b], Some("cp850"), "x").unwrap().text, "ø");
        for (id, text) in [("shiftjis", "日本語"), ("eucjp", "日本語"), ("gbk", "中文"), ("gb18030", "中文😀"), ("big5", "中文"), ("euckr", "한국어"), ("koi8r", "Привет"), ("windows1251", "Привет"),
            ("iso88595", "Привет"), ("windows874", "ไทย"), ("macroman", "café"), ("windows1250", "łódź"), ("iso885915", "€é"), ("cp437", "░Ç"), ("cp850", "¤Ð")]
        {
            let bytes = encode(text, id, true).unwrap();
            let d = decode(&bytes, Some(id), "x").unwrap();
            assert_eq!((d.text.as_str(), d.lossless), (text, true), "{id}");
        }
    }

    #[test]
    fn bom_of_recognises_all_three() {
        assert_eq!(bom_of(&[0xef, 0xbb, 0xbf, 1]), Some("utf8bom"));
        assert_eq!(bom_of(&[0xff, 0xfe]), Some("utf16le"));
        assert_eq!(bom_of(&[0xfe, 0xff]), Some("utf16be"));
        assert_eq!(bom_of(b"ab"), None);
    }
}
