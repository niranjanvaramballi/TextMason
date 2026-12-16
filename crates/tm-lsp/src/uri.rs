//! `file:` URIs: path <-> URI conversion with the escaping rules of `encodeURIComponent` / `decodeURIComponent`.
use crate::pathx;

fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b)
}

fn encode_component(s: &str, out: &mut String) {
    for &b in s.as_bytes() {
        if unreserved(b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
}

fn is_drive(seg: &str) -> bool {
    let b = seg.as_bytes();
    b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// File path (either platform's syntax) to a `file://` URI. UNC paths keep their server as the authority.
pub fn path_to_uri(p: &str) -> String {
    let mut s = p.replace('\\', "/");
    let mut authority = String::new();
    if s.starts_with("//") {
        match s[2..].find('/') {
            Some(i) => {
                authority = s[2..2 + i].to_string();
                s = s[2 + i..].to_string();
            }
            None => {
                authority = s[2..].to_string();
                s = "/".to_string();
            }
        }
    } else if is_drive(s.get(..2).unwrap_or("")) {
        s.insert(0, '/');
    }
    let mut out = format!("file://{authority}");
    for (i, seg) in s.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        if i == 1 && is_drive(seg) {
            out.push_str(seg);
        } else {
            encode_component(seg, &mut out);
        }
    }
    out
}

/// `decodeURIComponent`: None for a malformed escape or bytes that are not UTF-8.
fn decode_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok().filter(|_| hex.bytes().all(|c| c.is_ascii_hexdigit()))?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Dot segments are resolved by URL parsers before the path is read, also when written as `%2e`.
fn resolve_dots(path: &str) -> String {
    let dot = |s: &str| matches!(s.to_ascii_lowercase().as_str(), "." | "%2e");
    let dotdot = |s: &str| matches!(s.to_ascii_lowercase().as_str(), ".." | ".%2e" | "%2e." | "%2e%2e");
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = path.split('/').collect();
    for (i, seg) in segs.iter().enumerate().skip(1) {
        let last = i == segs.len() - 1;
        if dotdot(seg) {
            out.pop();
            if last {
                out.push("");
            }
        } else if dot(seg) {
            if last {
                out.push("");
            }
        } else {
            out.push(seg);
        }
    }
    format!("/{}", out.join("/"))
}

fn valid_host(h: &str) -> bool {
    if h.starts_with('[') {
        return h.ends_with(']');
    }
    !h.is_empty() && !h.chars().any(|c| c.is_whitespace() || "<>^|[]\\%#?@".contains(c))
}

/// File path of a `file:` URI, or None for other schemes and malformed URIs.
pub fn uri_to_path(uri: &str, platform: &str) -> Option<String> {
    let win = platform == "win32";
    if !uri.get(..5)?.eq_ignore_ascii_case("file:") {
        return None;
    }
    let rest = &uri[5..];
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, raw_path) = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find('/').unwrap_or(after.len());
            let host = &after[..end];
            if !host.is_empty() && !valid_host(host) {
                return None;
            }
            (host.to_ascii_lowercase(), after[end..].to_string())
        }
        None => (String::new(), if rest.starts_with('/') { rest.to_string() } else { format!("/{rest}") }),
    };
    let host = if host == "localhost" { String::new() } else { host };
    let raw_path = if raw_path.is_empty() { "/".to_string() } else { raw_path };
    let mut p = decode_component(&resolve_dots(&raw_path))?;
    if !host.is_empty() {
        p = format!("//{host}{p}");
    }
    if !win {
        return Some(p);
    }
    let b = p.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        p.remove(0);
    }
    Some(p.replace('/', &pathx::sep(true).to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_posix_drive_and_unc() {
        assert_eq!(path_to_uri("/home/a b/x#1.ts"), "file:///home/a%20b/x%231.ts");
        assert_eq!(uri_to_path("file:///home/a%20b/x%231.ts", "linux").unwrap(), "/home/a b/x#1.ts");
        assert_eq!(path_to_uri("C:\\Users\\me\\a.ts"), "file:///C:/Users/me/a.ts");
        assert_eq!(uri_to_path("file:///C:/Users/me/a.ts", "win32").unwrap(), "C:\\Users\\me\\a.ts");
        assert_eq!(uri_to_path("file:///c%3A/Users/me/a.ts", "win32").unwrap(), "c:\\Users\\me\\a.ts");
        assert_eq!(path_to_uri("\\\\server\\share\\f.txt"), "file://server/share/f.txt");
        assert_eq!(path_to_uri("\\\\server"), "file://server/");
        assert_eq!(uri_to_path("file://server/share/f.txt", "win32").unwrap(), "\\\\server\\share\\f.txt");
        assert_eq!(uri_to_path("file://server/share/f.txt", "linux").unwrap(), "//server/share/f.txt");
        assert_eq!(path_to_uri("/ü/日本/😀"), "file:///%C3%BC/%E6%97%A5%E6%9C%AC/%F0%9F%98%80");
        assert_eq!(uri_to_path("file:///%C3%BC/%E6%97%A5%E6%9C%AC/%F0%9F%98%80", "linux").unwrap(), "/ü/日本/😀");
        assert_eq!(path_to_uri("/a/it's(1)!~*.ts"), "file:///a/it's(1)!~*.ts");
    }

    #[test]
    fn rejects_other_schemes_and_malformed_uris() {
        assert_eq!(uri_to_path("untitled:Untitled-1", "linux"), None);
        assert_eq!(uri_to_path("file:///a/%zz", "linux"), None);
        assert_eq!(uri_to_path("file:///a/%", "linux"), None);
        assert_eq!(uri_to_path("file:///a/%ff", "linux"), None);
        assert_eq!(uri_to_path("file://[bad", "linux"), None);
        assert_eq!(uri_to_path("file://a b/x", "linux"), None);
        assert_eq!(uri_to_path("fi", "linux"), None);
        assert_eq!(uri_to_path("", "linux"), None);
    }

    #[test]
    fn url_parser_conventions() {
        assert_eq!(uri_to_path("FILE:///a/b", "linux").unwrap(), "/a/b");
        assert_eq!(uri_to_path("file:/a/b", "linux").unwrap(), "/a/b");
        assert_eq!(uri_to_path("file:a/b", "linux").unwrap(), "/a/b");
        assert_eq!(uri_to_path("file://localhost/a", "linux").unwrap(), "/a");
        assert_eq!(uri_to_path("file://SERVER/a", "linux").unwrap(), "//server/a");
        assert_eq!(uri_to_path("file:///a/b?x=1#frag", "linux").unwrap(), "/a/b");
        assert_eq!(uri_to_path("file://", "linux").unwrap(), "/");
        assert_eq!(uri_to_path("file://[::1]/a", "linux").unwrap(), "//[::1]/a");
        // dot segments cannot be used to climb out of a folder the check looks at
        assert_eq!(uri_to_path("file:///w/proj/../../etc/x", "linux").unwrap(), "/etc/x");
        assert_eq!(uri_to_path("file:///w/%2e%2E/x/./y", "linux").unwrap(), "/x/y");
        assert_eq!(uri_to_path("file:///w/a/..", "linux").unwrap(), "/w/");
        assert_eq!(uri_to_path("file:///w/a/.", "linux").unwrap(), "/w/a/");
        assert_eq!(uri_to_path("file:///../..", "linux").unwrap(), "/");
    }
}
