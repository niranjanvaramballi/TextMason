//! Remote paths are POSIX strings chosen by the server, never local paths: no containment applies, but they go into
//! FTP command lines, so control characters (CR/LF would start a new FTP command) are refused outright.

pub fn check(p: &str) -> Result<&str, String> {
    if p.is_empty() {
        return Err("Remote path is empty".into());
    }
    if p.chars().any(|c| c.is_control()) {
        return Err("Remote path contains control characters".into());
    }
    Ok(p)
}

/// A single name inside a folder (rename targets, new folders): no separators, not `.` or `..`.
pub fn check_name(n: &str) -> Result<&str, String> {
    check(n)?;
    if n.contains('/') || n == "." || n == ".." {
        return Err(format!("Invalid name: {n}"));
    }
    Ok(n)
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// Parent folder and file name; `None` for the root or a bare name without a folder.
pub fn split(p: &str) -> Option<(&str, &str)> {
    let t = p.trim_end_matches('/');
    let i = t.rfind('/')?;
    let name = &t[i + 1..];
    if name.is_empty() {
        return None;
    }
    Some((if i == 0 { "/" } else { &t[..i] }, name))
}

/// Sibling temporary name for an atomic save: hidden, unique per call, recognisable if a crash leaves it behind.
pub fn temp_sibling(p: &str) -> Option<String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let (dir, name) = split(p)?;
    let n = N.fetch_add(1, Ordering::Relaxed);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    Some(join(dir, &format!(".{name}.tm-{stamp:x}{n:x}.tmp")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_reject_control_characters_and_separators() {
        assert!(check("/a/b c.txt").is_ok());
        assert!(check("").is_err());
        assert!(check("/a\r\nDELE x").unwrap_err().contains("control"));
        assert!(check("/a\0").is_err());
        assert!(check_name("x.txt").is_ok());
        for bad in ["a/b", ".", "..", "", "a\nb"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn join_split_and_temp_names() {
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/x", "a"), "/x/a");
        assert_eq!(join("x/", "a"), "x/a");
        assert_eq!(split("/a/b.txt"), Some(("/a", "b.txt")));
        assert_eq!(split("/b.txt"), Some(("/", "b.txt")));
        assert_eq!(split("/a/dir/"), Some(("/a", "dir")));
        assert_eq!(split("/"), None);
        assert_eq!(split("bare"), None);
        let (t1, t2) = (temp_sibling("/d/f.txt").unwrap(), temp_sibling("/d/f.txt").unwrap());
        assert!(t1.starts_with("/d/.f.txt.tm-") && t1.ends_with(".tmp") && t1 != t2);
        assert!(temp_sibling("/").is_none());
    }
}
