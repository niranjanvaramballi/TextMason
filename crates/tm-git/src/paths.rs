//! Path arithmetic that does not touch the filesystem (like Node's path.resolve / path.relative).
use std::path::{Component, Path, PathBuf};

/// Absolute and without `.`/`..` components.
pub fn resolve(p: &Path) -> PathBuf {
    let mut out = if p.is_absolute() { PathBuf::new() } else { std::env::current_dir().unwrap_or_default() };
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `target` relative to `base` when it lies strictly below it, else None. `case_insensitive` for Windows paths.
pub fn relative_inside(base: &Path, target: &Path, case_insensitive: bool) -> Option<PathBuf> {
    let key = |c: Component| {
        let s = c.as_os_str().to_string_lossy().into_owned();
        if case_insensitive { s.to_lowercase() } else { s }
    };
    let mut b = base.components();
    let mut t = target.components();
    loop {
        match (b.next(), t.next()) {
            (None, Some(first)) => {
                let rest: PathBuf = std::iter::once(first).chain(t).collect();
                return (!rest.as_os_str().is_empty()).then_some(rest);
            }
            (Some(x), Some(y)) if key(x) == key(y) => {}
            _ => return None,
        }
    }
}

/// `git rev-parse` prints forward slashes on Windows.
pub fn from_git(p: &str) -> PathBuf {
    resolve(Path::new(&if cfg!(windows) { p.replace('/', "\\") } else { p.to_string() }))
}
