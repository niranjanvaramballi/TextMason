//! Shell detection, environment and working-folder rules for terminals. Everything here is a pure function of its inputs
//! (platform, environment, a file-exists probe), so every platform's behaviour is unit-tested on any host.
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub type Env = HashMap<String, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    pub id: String,
    pub name: String,
    pub path: String,
    pub args: Vec<String>,
}

fn shell(id: &str, name: &str, path: String, args: &[&str]) -> Shell {
    Shell { id: id.into(), name: name.into(), path, args: args.iter().map(|a| a.to_string()).collect() }
}

/// Environment lookup that ignores case on Windows, like `process.env` there. Empty values count as unset.
pub fn env_get<'a>(env: &'a Env, key: &str, platform: &str) -> Option<&'a str> {
    let v = env.get(key).map(String::as_str).or_else(|| {
        if platform == "win32" { env.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str()) } else { None }
    });
    v.filter(|s| !s.is_empty())
}

/// `path.win32.join`: parts joined with a backslash, forward slashes turned into backslashes, no doubled separators.
fn win_join(parts: &[&str]) -> String {
    let mut out = String::new();
    for p in parts.iter().filter(|p| !p.is_empty()) {
        let p = p.replace('/', "\\");
        if !out.is_empty() && !out.ends_with('\\') {
            out.push('\\');
        }
        out.push_str(if out.ends_with('\\') { p.trim_start_matches('\\') } else { &p });
    }
    out
}

fn basename(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// Shells available on this machine, default first.
pub fn detect_shells(platform: &str, env: &Env, exists: &dyn Fn(&str) -> bool, read_etc_shells: &dyn Fn() -> Option<String>) -> Vec<Shell> {
    if platform == "win32" {
        let get = |k: &str| env_get(env, k, platform);
        let sys = get("SystemRoot").or_else(|| get("windir")).unwrap_or("C:\\Windows").to_string();
        let pf: Vec<&str> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"].iter().filter_map(|k| get(k)).collect();
        let first = |list: Vec<String>| list.into_iter().find(|p| exists(p));
        let on_path = get("PATH").or_else(|| get("Path")).unwrap_or("").split(';').filter(|d| !d.is_empty()).map(|d| win_join(&[d, "pwsh.exe"])).find(|p| exists(p));
        let pwsh = on_path.or_else(|| first(pf.iter().map(|d| win_join(&[d, "PowerShell", "7", "pwsh.exe"])).collect()));
        let win_ps = win_join(&[&sys, "System32", "WindowsPowerShell", "v1.0", "powershell.exe"]);
        let mut git: Vec<String> = pf.iter().map(|d| win_join(&[d, "Git", "bin", "bash.exe"])).collect();
        if let Some(l) = get("LOCALAPPDATA") {
            git.push(win_join(&[l, "Programs", "Git", "bin", "bash.exe"]));
        }
        let cmd = get("ComSpec").map(str::to_string).unwrap_or_else(|| win_join(&[&sys, "System32", "cmd.exe"]));
        let mut out = vec![];
        if let Some(p) = pwsh {
            out.push(shell("pwsh", "PowerShell", p, &["-NoLogo"]));
        }
        out.push(shell("powershell", "Windows PowerShell", win_ps, &["-NoLogo"]));
        out.push(shell("cmd", "Command Prompt", cmd, &[]));
        if let Some(p) = first(git) {
            out.push(shell("gitbash", "Git Bash", p, &["--login", "-i"]));
        }
        return out;
    }
    let default = env_get(env, "SHELL", platform).map(str::to_string).unwrap_or_else(|| if platform == "darwin" { "/bin/zsh" } else { "/bin/bash" }.to_string());
    let listed: Vec<String> = read_etc_shells()
        .map(|t| t.lines().map(str::trim).filter(|l| l.starts_with('/') && !l.ends_with("nologin") && !l.ends_with("false")).map(str::to_string).collect())
        .unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for p in std::iter::once(default.clone()).chain(listed) {
        let name = basename(&p).to_string();
        if seen.contains(&name) || (p != default && !exists(&p)) {
            continue;
        }
        seen.insert(name.clone());
        out.push(Shell { id: name.clone(), name, path: p, args: if platform == "darwin" { vec!["-l".into()] } else { vec![] } });
    }
    out
}

/// The detected shells with the `terminal.shell` / `terminal.shellArgs` settings applied.
pub fn shells_with_settings(mut list: Vec<Shell>, settings: &serde_json::Map<String, Value>) -> Vec<Shell> {
    let custom = settings.get("terminal.shell").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    if let Some(c) = custom {
        let last = c.rsplit(['\\', '/']).next().unwrap_or(c);
        let name = if last.len() > 4 && last.is_char_boundary(last.len() - 4) && last[last.len() - 4..].eq_ignore_ascii_case(".exe") { &last[..last.len() - 4] } else { last };
        list.insert(0, Shell { id: "custom".into(), name: name.into(), path: c.into(), args: vec![] });
    }
    if let Some(args) = settings.get("terminal.shellArgs").and_then(Value::as_array) {
        let strs: Option<Vec<String>> = args.iter().map(|a| a.as_str().map(str::to_string)).collect();
        if let (Some(strs), Some(first)) = (strs, list.first_mut()) {
            if !strs.is_empty() {
                first.args = strs;
            }
        }
    }
    list
}

/// Environment for a new terminal: the app's own switches removed, `terminal.env` applied (null deletes), TERM set on POSIX.
pub fn build_env(base: &Env, extra: &Value, platform: &str) -> Env {
    let mut env = base.clone();
    env.remove("ELECTRON_RUN_AS_NODE");
    env.remove("ELECTRON_NO_ATTACH_CONSOLE");
    if let Value::Object(m) = extra {
        for (k, v) in m {
            match v {
                Value::Null => {
                    env.remove(k);
                }
                Value::String(s) => {
                    env.insert(k.clone(), s.clone());
                }
                _ => {}
            }
        }
    }
    env.insert("TERM_PROGRAM".into(), "TextMason".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    if platform != "win32" {
        env.insert("TERM".into(), "xterm-256color".into());
        if env.get("LANG").map_or(true, String::is_empty) {
            env.insert("LANG".into(), "en_US.UTF-8".into());
        }
    }
    env
}

pub fn home_dir() -> PathBuf {
    ["HOME", "USERPROFILE"].iter().filter_map(|k| std::env::var_os(k)).map(PathBuf::from).find(|p| !p.as_os_str().is_empty()).unwrap_or_else(std::env::temp_dir)
}

/// Explicit cwd, else `terminal.cwd` (absolute, or relative to the workspace folder), else the workspace folder, else home.
pub fn resolve_cwd(cwd: Option<&str>, folder: Option<&str>, setting: &str, home: &Path) -> PathBuf {
    let from_setting = if setting.is_empty() {
        None
    } else if Path::new(setting).is_absolute() {
        Some(PathBuf::from(setting))
    } else {
        folder.map(|f| Path::new(f).join(setting))
    };
    [cwd.map(PathBuf::from), from_setting, folder.map(PathBuf::from)].into_iter().flatten().find(|p| !p.as_os_str().is_empty() && p.is_dir()).unwrap_or_else(|| home.to_path_buf())
}

/// Arguments for the Basic (non-pty) terminal's shell, chosen by the shell's name.
pub fn basic_shell_args(shell: &str) -> Vec<String> {
    let lower = shell.to_lowercase();
    let v: &[&str] = if lower.contains("powershell") || lower.contains("pwsh") {
        &["-NoLogo", "-NoExit", "-Command", "-"]
    } else if lower.ends_with("cmd.exe") || lower == "cmd" {
        &["/Q", "/K", "prompt $P$G$_"]
    } else {
        &["-i"]
    };
    v.iter().map(|s| s.to_string()).collect()
}

/// The Basic terminal's shell: `terminal.shell`, then the per-platform setting, then `$SHELL`, then a fixed default.
pub fn basic_default_shell(platform: &str, env: &Env, settings: &serde_json::Map<String, Value>) -> String {
    let s = |k: &str| settings.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string);
    if let Some(v) = s("terminal.shell") {
        return v;
    }
    let shell_env = || env_get(env, "SHELL", platform).map(str::to_string);
    match platform {
        "win32" => s("terminal.shell.windows").unwrap_or_else(|| "cmd.exe".into()),
        "darwin" => s("terminal.shell.osx").or_else(shell_env).unwrap_or_else(|| "/bin/zsh".into()),
        _ => s("terminal.shell.linux").or_else(shell_env).unwrap_or_else(|| "/bin/bash".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn ids(l: &[Shell]) -> Vec<(&str, &str)> {
        l.iter().map(|s| (s.id.as_str(), s.path.as_str())).collect()
    }

    #[test]
    fn windows_pwsh_powershell_cmd_gitbash() {
        let have: HashSet<&str> = ["C:\\Tools\\pwsh.exe", "C:\\Program Files\\Git\\bin\\bash.exe"].into();
        let e = env(&[("Path", "C:\\Tools;"), ("SystemRoot", "C:\\Windows"), ("ProgramFiles", "C:\\Program Files"), ("ComSpec", "C:\\Windows\\system32\\cmd.exe")]);
        let list = detect_shells("win32", &e, &|p| have.contains(p), &|| None);
        assert_eq!(ids(&list), vec![("pwsh", "C:\\Tools\\pwsh.exe"), ("powershell", "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"), ("cmd", "C:\\Windows\\system32\\cmd.exe"), ("gitbash", "C:\\Program Files\\Git\\bin\\bash.exe")]);
        assert_eq!(list[3].args, vec!["--login", "-i"]);
        assert_eq!(list[0].args, vec!["-NoLogo"]);

        let have2: HashSet<&str> = ["D:\\PF\\PowerShell\\7\\pwsh.exe", "C:\\U\\AppData\\Local\\Programs\\Git\\bin\\bash.exe"].into();
        let e2 = env(&[("PATH", ""), ("ProgramFiles", "D:\\PF"), ("LOCALAPPDATA", "C:\\U\\AppData\\Local")]);
        let pf = detect_shells("win32", &e2, &|p| have2.contains(p), &|| None);
        assert_eq!(pf.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(), vec!["D:\\PF\\PowerShell\\7\\pwsh.exe", "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe", "C:\\Windows\\System32\\cmd.exe", "C:\\U\\AppData\\Local\\Programs\\Git\\bin\\bash.exe"]);

        let bare = detect_shells("win32", &env(&[("windir", "E:\\W")]), &|_| false, &|| None);
        assert_eq!(bare.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["powershell", "cmd"]);
        assert!(bare[0].path.starts_with("E:\\W\\System32"));
        // Windows environment names are case-insensitive
        assert_eq!(env_get(&env(&[("SYSTEMROOT", "X")]), "SystemRoot", "win32"), Some("X"));
        assert_eq!(env_get(&env(&[("SYSTEMROOT", "X")]), "SystemRoot", "linux"), None);
    }

    #[test]
    fn unix_default_shell_first_then_etc_shells() {
        let etc = "# comment\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/usr/sbin/nologin\n/bin/false\n/bin/missing\n".to_string();
        let mac = detect_shells("darwin", &env(&[]), &|p| p != "/bin/missing", &|| Some(etc.clone()));
        assert_eq!(ids(&mac), vec![("zsh", "/bin/zsh"), ("sh", "/bin/sh"), ("bash", "/bin/bash")]);
        assert_eq!(mac[0].args, vec!["-l"]);
        let lin = detect_shells("linux", &env(&[("SHELL", "/usr/bin/fish")]), &|_| true, &|| None);
        assert_eq!(lin, vec![Shell { id: "fish".into(), name: "fish".into(), path: "/usr/bin/fish".into(), args: vec![] }]);
        assert_eq!(detect_shells("linux", &env(&[("SHELL", "")]), &|_| false, &|| Some(String::new()))[0].path, "/bin/bash");
        assert!(!detect_shells(std::env::consts::OS, &env(&[]), &|p| Path::new(p).exists(), &|| None).is_empty());
    }

    #[test]
    fn settings_override_the_default_shell_and_its_args() {
        let base = || vec![shell("bash", "bash", "/bin/bash".into(), &[])];
        let m = |v: Value| v.as_object().unwrap().clone();
        let l = shells_with_settings(base(), &m(json!({"terminal.shell": " C:\\x\\nu.exe ", "terminal.shellArgs": []})));
        assert_eq!(l[0], Shell { id: "custom".into(), name: "nu".into(), path: "C:\\x\\nu.exe".into(), args: vec![] });
        assert_eq!(l.len(), 2);
        assert_eq!(shells_with_settings(base(), &m(json!({"terminal.shellArgs": ["-l", 3]})))[0].args, Vec::<String>::new());
        assert_eq!(shells_with_settings(base(), &m(json!({"terminal.shell": 5, "terminal.shellArgs": ["-l"]})))[0].args, vec!["-l"]);
        assert!(shells_with_settings(vec![], &m(json!({"terminal.shellArgs": ["-l"]}))).is_empty());
        assert_eq!(shells_with_settings(base(), &m(json!({"terminal.shell": "/opt/Zsh"})))[0].name, "Zsh");
        assert_eq!(shells_with_settings(base(), &m(json!({"terminal.shell": "é"})))[0].name, "é");
    }

    #[test]
    fn env_drops_electron_switches_applies_extras_and_sets_term() {
        let base = env(&[("ELECTRON_RUN_AS_NODE", "1"), ("ELECTRON_NO_ATTACH_CONSOLE", "1"), ("DROP", "x"), ("KEEP", "y")]);
        let e = build_env(&base, &json!({"DROP": null, "ADD": "z", "BAD": 3}), "linux");
        assert_eq!(e, env(&[("KEEP", "y"), ("ADD", "z"), ("TERM_PROGRAM", "TextMason"), ("COLORTERM", "truecolor"), ("TERM", "xterm-256color"), ("LANG", "en_US.UTF-8")]));
        assert_eq!(build_env(&env(&[("LANG", "de_DE.UTF-8")]), &json!("junk"), "darwin")["LANG"], "de_DE.UTF-8");
        assert_eq!(build_env(&env(&[("LANG", "")]), &Value::Null, "linux")["LANG"], "en_US.UTF-8");
        assert!(!build_env(&env(&[]), &Value::Null, "win32").contains_key("TERM"));
    }

    #[test]
    fn cwd_precedence() {
        let tmp = tm_core::testing::temp_dir("cwd");
        std::fs::create_dir_all(tmp.join("sub")).unwrap();
        let t = tmp.to_str().unwrap();
        let sys = std::env::temp_dir();
        let home = Path::new("/h");
        assert_eq!(resolve_cwd(Some(t), Some("/"), "/", home), tmp);
        assert_eq!(resolve_cwd(None, Some(t), sys.to_str().unwrap(), home), sys);
        assert_eq!(resolve_cwd(None, Some(t), "sub", home), tmp.join("sub"));
        assert_eq!(resolve_cwd(None, None, "sub", home), home);
        assert_eq!(resolve_cwd(Some("/does/not/exist"), Some(t), "", home), tmp);
        assert_eq!(resolve_cwd(Some(""), None, "", home), home);
        assert!(!home_dir().as_os_str().is_empty());
    }

    #[test]
    fn basic_terminal_shell_and_args() {
        let m = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(basic_default_shell("linux", &env(&[]), &m(json!({"terminal.shell": "/bin/sh"}))), "/bin/sh");
        assert_eq!(basic_default_shell("win32", &env(&[]), &m(json!({}))), "cmd.exe");
        assert_eq!(basic_default_shell("win32", &env(&[]), &m(json!({"terminal.shell.windows": "pwsh.exe"}))), "pwsh.exe");
        assert_eq!(basic_default_shell("darwin", &env(&[]), &m(json!({}))), "/bin/zsh");
        assert_eq!(basic_default_shell("darwin", &env(&[("SHELL", "/bin/fish")]), &m(json!({"terminal.shell.osx": "/bin/ksh"}))), "/bin/ksh");
        assert_eq!(basic_default_shell("linux", &env(&[("SHELL", "/bin/dash")]), &m(json!({"terminal.shell.linux": ""}))), "/bin/dash");
        assert_eq!(basic_default_shell("linux", &env(&[]), &m(json!({}))), "/bin/bash");
        assert_eq!(basic_shell_args("C:\\x\\PowerShell.exe")[3], "-");
        assert_eq!(basic_shell_args("pwsh").len(), 4);
        assert_eq!(basic_shell_args("C:\\Windows\\System32\\cmd.exe")[0], "/Q");
        assert_eq!(basic_shell_args("CMD")[1], "/K");
        assert_eq!(basic_shell_args("/bin/bash"), vec!["-i"]);
    }
}
