//! Finds the Git executable. Desktop apps often start with a PATH that does not include Git: macOS apps opened
//! from Finder get /usr/bin:/bin:/usr/sbin:/sbin only, and on Windows Git for Windows can be installed without
//! adding itself to PATH, or after TextMason started. So besides PATH this checks the standard install folders.
//! Everything platform-specific is a pure function taking the platform name ("win32", "darwin", "linux").
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GitHit {
    pub path: String,
    /// "setting", "path" or "install"
    pub source: &'static str,
}

fn is_file(p: &str) -> bool {
    Path::new(p).is_file()
}

fn list_dir(d: &str) -> Vec<String> {
    std::fs::read_dir(d).map(|rd| rd.filter_map(|e| e.ok()?.file_name().into_string().ok()).collect()).unwrap_or_default()
}

/// The environment's PATH entry, whatever its case on Windows ("Path").
pub fn path_key(env: &HashMap<String, String>) -> String {
    env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).cloned().unwrap_or_else(|| "PATH".into())
}

fn is_absolute(platform: &str, p: &str) -> bool {
    if platform != "win32" {
        return p.starts_with('/');
    }
    let b = p.as_bytes();
    matches!(b.first(), Some(b'/' | b'\\')) || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\'))
}

fn join(platform: &str, parts: &[&str]) -> String {
    let sep = if platform == "win32" { "\\" } else { "/" };
    let mut out = String::new();
    for p in parts {
        if !out.is_empty() && !out.ends_with(['/', '\\']) {
            out.push_str(sep);
        }
        out.push_str(p);
    }
    out
}

fn dirname(platform: &str, p: &str) -> String {
    let cut = if platform == "win32" { p.rfind(['/', '\\']) } else { p.rfind('/') };
    match cut {
        Some(0) => p[..1].to_string(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

fn by_version(a: &str, b: &str) -> std::cmp::Ordering {
    let nums = |s: &str| s.trim_start_matches("app-").split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (pa, pb) = (nums(a), nums(b));
    (0..pa.len().max(pb.len())).map(|i| pa.get(i).unwrap_or(&0).cmp(pb.get(i).unwrap_or(&0))).find(|o| o.is_ne()).unwrap_or(std::cmp::Ordering::Equal)
}

fn env_of<'a>(env: &'a HashMap<String, String>, k: &str) -> Option<&'a str> {
    env.get(k).map(String::as_str).filter(|v| !v.is_empty())
}

/// Install folders to check after PATH, most likely first.
pub fn git_candidates(platform: &str, env: &HashMap<String, String>, home: &str, readdir: &dyn Fn(&str) -> Vec<String>) -> Vec<String> {
    match platform {
        "win32" => {
            let mut out = Vec::new();
            let mut roots: Vec<&str> = Vec::new();
            for r in [env_of(env, "ProgramW6432"), env_of(env, "ProgramFiles"), env_of(env, "ProgramFiles(x86)"), Some("C:\\Program Files")].into_iter().flatten() {
                if !roots.contains(&r) {
                    roots.push(r);
                }
            }
            for r in roots {
                out.push(join(platform, &[r, "Git", "cmd", "git.exe"]));
                out.push(join(platform, &[r, "Git", "bin", "git.exe"]));
            }
            let local = env_of(env, "LOCALAPPDATA").map_or_else(|| join(platform, &[home, "AppData", "Local"]), String::from);
            out.push(join(platform, &[&local, "Programs", "Git", "cmd", "git.exe"]));
            out.push(join(platform, &[env_of(env, "USERPROFILE").unwrap_or(home), "scoop", "apps", "git", "current", "cmd", "git.exe"]));
            // GitHub Desktop's own copy of Git, newest version folder first
            let desk = join(platform, &[&local, "GitHubDesktop"]);
            let mut apps: Vec<String> = readdir(&desk).into_iter().filter(|n| n.strip_prefix("app-").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))).collect();
            apps.sort_by(|a, b| by_version(b, a));
            for d in apps {
                out.push(join(platform, &[&desk, &d, "resources", "app", "git", "cmd", "git.exe"]));
            }
            out
        }
        // /usr/bin/git is only a stub until the Command Line Tools are installed, so the real binaries come first
        "darwin" => ["/opt/homebrew/bin/git", "/usr/local/bin/git", "/Library/Developer/CommandLineTools/usr/bin/git", "/Applications/Xcode.app/Contents/Developer/usr/bin/git", "/opt/local/bin/git"].map(String::from).to_vec(),
        _ => ["/usr/bin/git", "/usr/local/bin/git", "/bin/git"].map(String::from).to_vec(),
    }
}

/// The Git executable to use. `setting` is the user's git.path; it wins when it names an existing file.
pub fn locate_git(platform: &str, env: &HashMap<String, String>, setting: &str, exists: &dyn Fn(&str) -> bool, home: &str, readdir: &dyn Fn(&str) -> Vec<String>) -> Option<GitHit> {
    let win = platform == "win32";
    let s = setting.trim();
    let s = s.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(s);
    if !s.is_empty() && is_absolute(platform, s) && exists(s) {
        return Some(GitHit { path: s.into(), source: "setting" });
    }
    let name = if win { "git.exe" } else { "git" };
    let path = env.get(&path_key(env)).map(String::as_str).unwrap_or("");
    for d in path.split(if win { ';' } else { ':' }) {
        // a relative PATH entry would make the result depend on the current folder
        if d.is_empty() || !is_absolute(platform, d) || (!win && platform == "darwin" && d == "/usr/bin") {
            continue;
        }
        let p = join(platform, &[d, name]);
        if exists(&p) {
            return Some(GitHit { path: p, source: "path" });
        }
    }
    if let Some(p) = git_candidates(platform, env, home, readdir).into_iter().find(|p| exists(p)) {
        return Some(GitHit { path: p, source: "install" });
    }
    (platform == "darwin" && exists("/usr/bin/git")).then(|| GitHit { path: "/usr/bin/git".into(), source: "path" })
}

/// What to tell the user when Git cannot be found or run.
pub fn git_install_hint(platform: &str) -> &'static str {
    match platform {
        "win32" => "Install Git for Windows from https://git-scm.com/download/win (or run: winget install --id Git.Git -e --source winget), or choose git.exe with \"Git: Locate Git Executable…\".",
        "darwin" => "Install Git with the Command Line Tools (run: xcode-select --install) or Homebrew (brew install git), or choose it with \"Git: Locate Git Executable…\".",
        _ => "Install Git with your package manager (for example: sudo apt install git), or choose it with \"Git: Locate Git Executable…\".",
    }
}

/// The PATH value that also contains `dir`, or None when it already does.
pub fn path_with_dir(platform: &str, current: &str, dir: &str) -> Option<String> {
    let win = platform == "win32";
    let sep = if win { ';' } else { ':' };
    let has = current.split(sep).any(|p| if win { p.eq_ignore_ascii_case(dir) } else { p == dir });
    (!has).then(|| if current.is_empty() { dir.to_string() } else { format!("{current}{sep}{dir}") })
}

/// Turns the failure of `git --version` into the message shown to the user.
pub fn version_failure(bin: &str, why: &str) -> String {
    let lower = why.to_lowercase();
    if lower.contains("xcrun") || lower.contains("developer path") || lower.contains("commandlinetools") {
        return "The Command Line Tools that contain Git are not installed (run: xcode-select --install)".into();
    }
    format!("Cannot run {bin}: {}", why.lines().next().unwrap_or(why))
}

/// `git --version` of an executable: "git version 2.47.1" etc., or why it does not run.
pub async fn git_version(bin: &str) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(bin);
    cmd.arg("--version").stdin(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let out = match tokio::time::timeout(Duration::from_secs(15), crate::service::output_retrying_busy(&mut cmd)).await {
        Err(_) => return Err(version_failure(bin, "timed out")),
        Ok(Err(e)) => return Err(version_failure(bin, &e.to_string())),
        Ok(Ok(o)) => o,
    };
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || !stdout.starts_with("git version ") {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let why = if !stderr.is_empty() { stderr } else if !out.status.success() { format!("exit code {}", out.status.code().unwrap_or(-1)) } else if !stdout.is_empty() { stdout } else { "no output".into() };
        return Err(version_failure(bin, &why));
    }
    Ok(stdout)
}

/// Keeps the resolved Git executable. `resolve` returns the path or None; `invalidate` makes the next call look
/// again (after a settings change, or when the executable disappeared). The folder of a Git found outside PATH is
/// added to this process's PATH so the terminal, user tools and language servers find it too.
#[derive(Default)]
pub struct Locator {
    cached: Mutex<Option<Option<GitHit>>>,
}

impl Locator {
    pub fn invalidate(&self) {
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// `setting` is only evaluated when a lookup is needed.
    pub fn info_with(&self, platform: &str, env: &mut HashMap<String, String>, setting: impl FnOnce() -> String, locate: impl FnOnce(&str, &HashMap<String, String>, &str) -> Option<GitHit>) -> (Option<GitHit>, Option<String>) {
        let mut guard = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        let mut new_path = None;
        if guard.is_none() {
            let hit = locate(platform, env, &setting());
            if let Some(h) = hit.as_ref().filter(|h| h.source != "path") {
                let key = path_key(env);
                let dir = dirname(platform, &h.path);
                new_path = path_with_dir(platform, env.get(&key).map(String::as_str).unwrap_or(""), &dir);
                if let Some(p) = &new_path {
                    env.insert(key, p.clone());
                }
            }
            *guard = Some(hit);
        }
        (guard.clone().flatten(), new_path)
    }

    /// The Git to use on this machine, reading and updating the real process environment.
    pub fn info(&self, setting: impl FnOnce() -> String) -> Option<GitHit> {
        let platform = tm_core::platform();
        let mut env: HashMap<String, String> = std::env::vars().collect();
        let (hit, new_path) = self.info_with(platform, &mut env, setting, |pl, env, s| {
            let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default();
            locate_git(pl, env, s, &is_file, &home, &list_dir)
        });
        if let Some(p) = new_path {
            std::env::set_var(path_key(&env), p);
        }
        hit
    }

    pub fn resolve(&self, setting: impl FnOnce() -> String) -> Option<String> {
        self.info(setting).map(|h| h.path)
    }
}

/// Removes // and /* */ comments and trailing commas, only outside strings (settings files allow both).
pub fn strip_json_comments(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let (mut out, mut in_str, mut i) = (String::new(), false, 0);
    while i < c.len() {
        let ch = c[i];
        if in_str {
            out.push(ch);
            if ch == '\\' {
                i += 1;
                if let Some(n) = c.get(i) {
                    out.push(*n);
                }
            } else if ch == '"' {
                in_str = false;
            }
        } else if ch == '"' {
            in_str = true;
            out.push(ch);
        } else if ch == '/' && c.get(i + 1) == Some(&'/') {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            out.push('\n');
        } else if ch == '/' && c.get(i + 1) == Some(&'*') {
            i += 2;
            while i < c.len() && !(c[i] == '*' && c.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 1;
        } else if ch == ',' && c[i + 1..].iter().find(|x| !x.is_whitespace()).is_some_and(|x| *x == '}' || *x == ']') {
            // trailing comma
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// The `git.path` setting from the settings store file the UI writes (`User/settings.json` in the user data folder).
pub fn read_git_path_setting(user_data: &Path) -> String {
    std::fs::read_to_string(user_data.join("User").join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&strip_json_comments(&t)).ok())
        .and_then(|v| v.get("git.path").and_then(|p| p.as_str().map(String::from)))
        .unwrap_or_default()
}
