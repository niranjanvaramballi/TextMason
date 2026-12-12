//! Decoding of file contents read from Git, the way the editor opens files: a BOM decides, then UTF-16 without BOM
//! is recognised by its NUL pattern, then valid UTF-8, and anything else is Windows-1252.

const CP1252: [u16; 32] = [
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F, 0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Enc {
    Utf8,
    Utf16Le,
    Utf16Be,
    Cp1252,
}

/// Heuristic UTF-16 without BOM: many NULs on alternating positions.
fn guess_utf16(buf: &[u8]) -> Option<Enc> {
    let n = buf.len().min(4096) & !1;
    if n < 4 {
        return None;
    }
    let (mut even, mut odd) = (0usize, 0usize);
    for pair in buf[..n].chunks_exact(2) {
        even += usize::from(pair[0] == 0);
        odd += usize::from(pair[1] == 0);
    }
    let half = n as f64 / 2.0;
    if odd as f64 > half * 0.4 && (even as f64) < half * 0.05 {
        Some(Enc::Utf16Le)
    } else if even as f64 > half * 0.4 && (odd as f64) < half * 0.05 {
        Some(Enc::Utf16Be)
    } else {
        None
    }
}

/// Text of `buf`; a BOM is dropped.
pub fn decode(buf: &[u8]) -> String {
    let (enc, skip) = if buf.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (Enc::Utf8, 3)
    } else if buf.starts_with(&[0xFF, 0xFE]) {
        (Enc::Utf16Le, 2)
    } else if buf.starts_with(&[0xFE, 0xFF]) {
        (Enc::Utf16Be, 2)
    } else if let Some(e) = guess_utf16(buf) {
        (e, 0)
    } else if std::str::from_utf8(buf).is_ok() {
        (Enc::Utf8, 0)
    } else {
        (Enc::Cp1252, 0)
    };
    let body = &buf[skip..];
    match enc {
        Enc::Utf8 => String::from_utf8_lossy(body).into_owned(),
        Enc::Utf16Le | Enc::Utf16Be => {
            let units = body.chunks(2).map(|c| {
                let (a, b) = (c[0], *c.get(1).unwrap_or(&0));
                if enc == Enc::Utf16Le { u16::from_le_bytes([a, b]) } else { u16::from_be_bytes([a, b]) }
            });
            char::decode_utf16(units).map(|r| r.unwrap_or('\u{FFFD}')).collect()
        }
        Enc::Cp1252 => body
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => char::from_u32(u32::from(CP1252[usize::from(b - 0x80)])).unwrap_or('\u{FFFD}'),
                _ => char::from(b),
            })
            .collect(),
    }
}
