//! Finding and starting server programs: PATH lookup, Windows batch shims, workspace root detection.
//! Platform rules are parameters (not `cfg`) so every platform's behaviour is unit-tested here.
use crate::pathx::{basename, dirname, extname, is_absolute, is_within, join, same_path, sep};
use std::collections::HashMap;

pub type Env = HashMap<String, String>;

/// The environment's PATH entry, whatever its case on Windows ("Path").
pub fn path_key(env: &Env) -> String {
    env.keys().find(|k| k.eq_ignore_ascii_case("PATH")).cloned().unwrap_or_else(|| "PATH".into())
}

/// An executable file: on POSIX the execute bit must be usable by this user (Windows decides by extension).
pub fn is_executable(path: &str, platform: &str) -> bool {
    if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return false;
    }
    #[cfg(unix)]
    if platform != "win32" {
        return std::ffi::CString::new(path).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 });
    }
    let _ = platform;
    true
}

/// Directories GUI apps often miss on PATH (macOS apps started from Finder get a minimal PATH).
fn extra_dirs(home: &str) -> Vec<String> {
    let mut v: Vec<String> = ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"].iter().map(|s| s.to_string()).collect();
    v.extend([".local/bin", ".npm-global/bin", ".cargo/bin", "go/bin", ".dotnet/tools"].iter().map(|d| join(&[home, d], false)));
    v
}

/// Resolve a command to an executable file, like `which` / `where`. Relative PATH entries are ignored.
pub fn which(cmd: &str, platform: &str, env: &Env, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let win = platform == "win32";
    let exts: Vec<String> = if win {
        env.get("PATHEXT").map(String::as_str).unwrap_or(".COM;.EXE;.BAT;.CMD").split(';').filter(|e| !e.is_empty()).map(str::to_string).collect()
    } else {
        vec![String::new()]
    };
    let variants = |base: &str| -> Vec<String> {
        let ext = extname(base, win);
        if win && exts.iter().any(|e| e.eq_ignore_ascii_case(&ext)) {
            vec![base.to_string()]
        } else {
            exts.iter().map(|e| format!("{base}{e}")).collect()
        }
    };
    if cmd.contains(['/', '\\']) {
        return if is_absolute(cmd, win) { variants(cmd).into_iter().find(|v| exists(v)) } else { None };
    }
    let list = env.get(&path_key(env)).map(String::as_str).unwrap_or("");
    let mut dirs: Vec<String> = list.split(if win { ';' } else { ':' }).filter(|d| !d.is_empty() && is_absolute(d, win)).map(str::to_string).collect();
    if !win {
        let home = env.get("HOME").cloned().or_else(|| std::env::var("HOME").ok()).unwrap_or_default();
        dirs.extend(extra_dirs(&home));
    }
    dirs.iter().find_map(|d| variants(&join(&[d, cmd], win)).into_iter().find(|v| exists(v)))
}

#[derive(Debug, PartialEq)]
pub struct SpawnSpec {
    pub command: String,
    pub args: Vec<String>,
    /// Run through `cmd.exe` (Windows batch files that cannot be run another way).
    pub shell: bool,
}

/// What `spawn_spec` needs from the machine, replaceable in tests.
pub struct SpecIo<'a> {
    pub read: &'a dyn Fn(&str) -> Option<String>,
    pub exists: &'a dyn Fn(&str) -> bool,
    pub node: &'a dyn Fn() -> Option<String>,
}

/// The target script of an npm shim: the first `"%dp0%\path\to\script.js"` in the batch file.
fn shim_script(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    for (open, _) in text.match_indices('"') {
        let rest = &lower[open + 1..];
        let Some(after) = rest.strip_prefix('%') else { continue };
        let after = after.strip_prefix('~').unwrap_or(after);
        let Some(after) = after.strip_prefix("dp0%") else { continue };
        let skip = open + 1 + (rest.len() - after.len());
        let body = &text[skip..];
        let body = body.strip_prefix('\\').unwrap_or(body);
        let Some(end) = body.find('"') else { continue };
        let cap = &body[..end];
        let low = cap.to_ascii_lowercase();
        let stem = [".js", ".cjs", ".mjs"].iter().find_map(|e| low.strip_suffix(e).map(|s| s.len()));
        if !cap.contains('%') && stem.is_some_and(|n| n > 0) {
            return Some(cap.to_string());
        }
    }
    None
}

/// Spawn arguments for a resolved executable. Windows npm shims (.cmd) are run as `node <script>` when the shim's
/// target can be read, which avoids cmd.exe; otherwise cmd.exe runs the shim and arguments that cmd.exe cannot quote
/// safely (% " and line breaks, see "BatBadBut") are refused.
pub fn spawn_spec(file: &str, args: &[String], platform: &str, io: &SpecIo) -> Result<SpawnSpec, String> {
    let lower = file.to_ascii_lowercase();
    if platform != "win32" || !(lower.ends_with(".cmd") || lower.ends_with(".bat")) {
        return Ok(SpawnSpec { command: file.to_string(), args: args.to_vec(), shell: false });
    }
    let dir = dirname(file, true);
    let script = (io.read)(file).and_then(|t| shim_script(&t));
    let local_node = join(&[&dir, "node.exe"], true);
    let node_exe = if (io.exists)(&local_node) { Some(local_node) } else { (io.node)() };
    if let (Some(script), Some(node_exe)) = (&script, node_exe) {
        let full = join(&[&dir, script], true);
        if (io.exists)(&full) {
            let mut a = vec![full];
            a.extend(args.iter().cloned());
            return Ok(SpawnSpec { command: node_exe, args: a, shell: false });
        }
    }
    if args.iter().any(|a| a.contains(['"', '%', '\r', '\n'])) {
        return Err(format!("Argument cannot be passed safely to {}", basename(file, true)));
    }
    let q = |s: &str| if s.contains(|c: char| c.is_whitespace() || "&|<>^()".contains(c)) { format!("\"{s}\"") } else { s.to_string() };
    Ok(SpawnSpec { command: q(file), args: args.iter().map(|a| q(a)).collect(), shell: true })
}

/// Nearest folder (walking up from the file) that contains one of the root patterns; never above the open folder.
pub fn find_root(file: &str, patterns: &[String], folder: Option<&str>, win: bool, exists: &dyn Fn(&str) -> bool) -> String {
    let inside = folder.is_some_and(|f| is_within(file, f, win));
    let mut dir = dirname(file, win);
    loop {
        if patterns.iter().any(|p| exists(&join(&[&dir, p], win))) {
            return dir;
        }
        let up = dirname(&dir, win);
        if up == dir || (inside && folder.is_some_and(|f| same_path(&dir, f, win))) {
            break;
        }
        dir = up;
    }
    match folder {
        Some(f) if inside => f.to_string(),
        _ => dirname(file, win),
    }
}

fn tsserver_rel(win: bool) -> String {
    ["node_modules", "typescript", "lib", "tsserver.js"].join(&sep(win).to_string())
}

/// TypeScript's tsserver.js installed globally next to typescript-language-server, if any.
pub fn global_tsserver(resolved: &str, win: bool, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let bin = dirname(resolved, win);
    let rel = tsserver_rel(win);
    [join(&[&bin, &rel], win), join(&[&bin, "..", "lib", &rel], win)].into_iter().find(|p| exists(p))
}

/// A workspace's own tsserver.js (root or a parent folder).
pub fn workspace_tsserver(root: &str, win: bool, exists: &dyn Fn(&str) -> bool) -> Option<String> {
    let rel = tsserver_rel(win);
    let mut dir = root.to_string();
    loop {
        let candidate = join(&[&dir, &rel], win);
        if exists(&candidate) {
            return Some(candidate);
        }
        let up = dirname(&dir, win);
        if up == dir {
            return None;
        }
        dir = up;
    }
}

/// Real path with symlinks resolved; for a path that does not exist yet, its nearest existing ancestor is resolved.
pub fn real_path(p: &str) -> String {
    match std::fs::canonicalize(p) {
        Ok(r) => tm_trust::strip_verbatim(&r.to_string_lossy()),
        Err(_) => {
            let win = cfg!(windows);
            let up = dirname(p, win);
            if up == p {
                return p.to_string();
            }
            let name = basename(p, win);
            if name.is_empty() {
                return p.to_string();
            }
            join(&[&real_path(&up), &name], win)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn set(items: &[&str]) -> impl Fn(&str) -> bool {
        let s: HashSet<String> = items.iter().map(|s| s.to_string()).collect();
        move |p: &str| s.contains(p)
    }

    #[test]
    fn path_key_any_case() {
        assert_eq!(path_key(&env(&[("Path", "x")])), "Path");
        assert_eq!(path_key(&env(&[("PATH", "x")])), "PATH");
        assert_eq!(path_key(&env(&[])), "PATH");
    }

    #[test]
    fn which_on_every_platform() {
        let files = set(&["C:\\bin\\tsls.CMD", "/usr/local/bin/gopls", "/home/u/.cargo/bin/rust-analyzer", "/opt/x/clangd", "C:\\tools\\jdtls.BAT", "C:\\py\\python3.12.EXE"]);
        assert_eq!(which("tsls", "win32", &env(&[("Path", "C:\\nope;C:\\bin"), ("PATHEXT", ".EXE;.CMD")]), &files).unwrap(), "C:\\bin\\tsls.CMD");
        assert_eq!(which("tsls", "win32", &env(&[]), &|p| p == "C:\\bin\\tsls.CMD"), None);
        assert_eq!(which("C:\\tools\\jdtls", "win32", &env(&[]), &files).unwrap(), "C:\\tools\\jdtls.BAT");
        assert_eq!(which("C:\\tools\\jdtls.BAT", "win32", &env(&[]), &files).unwrap(), "C:\\tools\\jdtls.BAT");
        assert_eq!(which("gopls", "darwin", &env(&[("PATH", "/usr/bin"), ("HOME", "/home/u")]), &files).unwrap(), "/usr/local/bin/gopls");
        assert_eq!(which("rust-analyzer", "linux", &env(&[("HOME", "/home/u")]), &files).unwrap(), "/home/u/.cargo/bin/rust-analyzer");
        assert_eq!(which("/opt/x/clangd", "linux", &env(&[]), &files).unwrap(), "/opt/x/clangd");
        assert_eq!(which("/opt/x/none", "linux", &env(&[]), &files), None);
        assert_eq!(which("python3.12", "win32", &env(&[("PATH", "C:\\py"), ("PATHEXT", ".EXE")]), &files).unwrap(), "C:\\py\\python3.12.EXE");
        assert_eq!(which("relative\\x", "win32", &env(&[]), &|_| true), None);
        assert_eq!(which("x", "win32", &env(&[("PATH", "rel;C:\\a")]), &|p| p == "rel\\x.COM"), None, "relative PATH entries are ignored");
    }

    // Windows has no execute bit: there the extension decides, see `which_on_every_platform`
    #[cfg(unix)]
    #[test]
    fn which_checks_the_execute_bit() {
        use std::os::unix::fs::PermissionsExt;
        let d = tm_core::testing::temp_dir("lsp-which");
        let f = d.join("srv");
        std::fs::write(&f, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        let e = env(&[("PATH", d.to_str().unwrap()), ("HOME", "/nonexistent")]);
        let check = |p: &str| is_executable(p, "linux");
        assert_eq!(which("srv", "linux", &e, &check), None, "not executable");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(which("srv", "linux", &e, &check).unwrap(), f.to_str().unwrap());
        assert!(!is_executable(d.to_str().unwrap(), "linux"), "a folder is not a program");
        assert!(!is_executable("/nonexistent/x", "linux"));
        assert!(is_executable(f.to_str().unwrap(), "win32"), "Windows has no execute bit");
        assert_eq!(which("./srv", "linux", &e, &check), None, "relative command paths are resolved by the caller");
    }

    const SHIM: &str = "@ECHO off\r\nSET dp0=%~dp0\r\n\"%_prog%\"  \"%dp0%\\node_modules\\typescript-language-server\\lib\\cli.mjs\" %*\r\n";

    #[test]
    fn spawn_spec_runs_npm_shims_through_node() {
        let script = "C:\\npm\\node_modules\\typescript-language-server\\lib\\cli.mjs";
        let read = |_: &str| Some(SHIM.to_string());
        let exists = set(&[script, "C:\\npm\\node.exe"]);
        let io = SpecIo { read: &read, exists: &exists, node: &|| None };
        let args = vec!["--stdio".to_string()];
        assert_eq!(spawn_spec("C:\\npm\\tsls.cmd", &args, "win32", &io).unwrap(), SpawnSpec { command: "C:\\npm\\node.exe".into(), args: vec![script.into(), "--stdio".into()], shell: false });
        let exists = set(&[script]);
        let io = SpecIo { read: &read, exists: &exists, node: &|| Some("C:\\node\\node.exe".into()) };
        assert_eq!(spawn_spec("C:\\npm\\tsls.cmd", &["a%b".into()], "win32", &io).unwrap().command, "C:\\node\\node.exe");
    }

    #[test]
    fn spawn_spec_falls_back_to_cmd_and_refuses_unsafe_arguments() {
        let unreadable = |_: &str| None;
        let none = |_: &str| false;
        let io = SpecIo { read: &unreadable, exists: &none, node: &|| None };
        let args: Vec<String> = ["--stdio", "a b", "c(d)"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            spawn_spec("C:\\Program Files\\x\\ls.cmd", &args, "win32", &io).unwrap(),
            SpawnSpec { command: "\"C:\\Program Files\\x\\ls.cmd\"".into(), args: vec!["--stdio".into(), "\"a b\"".into(), "\"c(d)\"".into()], shell: true }
        );
        for bad in ["%PATH%", "x\"y", "a\nb", "a\rb"] {
            let e = spawn_spec("C:\\x\\ls.bat", &[bad.to_string()], "win32", &io).unwrap_err();
            assert_eq!(e, "Argument cannot be passed safely to ls.bat");
        }
        let nothing = |_: &str| Some("no script here".to_string());
        let all = |_: &str| true;
        let io = SpecIo { read: &nothing, exists: &all, node: &|| Some("n".into()) };
        assert_eq!(spawn_spec("C:\\x\\ls.cmd", &[], "win32", &io).unwrap(), SpawnSpec { command: "C:\\x\\ls.cmd".into(), args: vec![], shell: true });
        assert!(!spawn_spec("C:\\bin\\clangd.exe", &["--x".into()], "win32", &io).unwrap().shell);
        assert_eq!(spawn_spec("/usr/bin/gopls", &[], "linux", &io).unwrap(), SpawnSpec { command: "/usr/bin/gopls".into(), args: vec![], shell: false });
        assert!(!spawn_spec("/x/ls.cmd", &[], "linux", &io).unwrap().shell, "batch files are a Windows thing");
    }

    #[test]
    fn shim_script_patterns() {
        assert_eq!(shim_script(SHIM).unwrap(), "node_modules\\typescript-language-server\\lib\\cli.mjs");
        assert_eq!(shim_script("\"%~dp0%\\x.CJS\"").unwrap(), "x.CJS");
        assert_eq!(shim_script("\"%dp0%x.js\"").unwrap(), "x.js");
        assert_eq!(shim_script("\"%dp0%\\a%b.js\" \"%dp0%\\ok.js\"").unwrap(), "ok.js", "a quote pair with a percent sign inside is skipped");
        assert_eq!(shim_script("\"%dp0%\\x.txt\""), None);
        assert_eq!(shim_script("\"%dp0%\\.js\""), None);
        assert_eq!(shim_script("\"%dp0%\\x.js"), None);
        assert_eq!(shim_script("\"nothing\""), None);
    }

    #[test]
    fn find_root_stops_at_the_open_folder() {
        let has = set(&["/w/proj/package.json", "/w/.git", "/home/u/package.json"]);
        let pats = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(find_root("/w/proj/src/a.ts", &pats(&["package.json", ".git"]), Some("/w"), false, &has), "/w/proj");
        assert_eq!(find_root("/w/other/a.ts", &pats(&["package.json"]), Some("/w"), false, &has), "/w");
        assert_eq!(find_root("/home/u/w/a.ts", &pats(&["package.json"]), Some("/home/u/w"), false, &has), "/home/u/w", "does not climb above the folder");
        assert_eq!(find_root("/elsewhere/x/a.ts", &pats(&["package.json"]), Some("/w"), false, &has), "/elsewhere/x");
        assert_eq!(find_root("/home/u/q/a.ts", &pats(&["package.json"]), None, false, &has), "/home/u");
        assert_eq!(find_root("/q/a.ts", &pats(&["nothing"]), None, false, &has), "/q", "stops at the file system root");
        let wh = set(&["C:\\p\\pom.xml"]);
        assert_eq!(find_root("C:\\p\\src\\A.java", &pats(&["pom.xml"]), Some("D:\\x"), true, &wh), "C:\\p");
        assert_eq!(find_root("C:\\q\\A.java", &pats(&["pom.xml"]), Some("C:\\q"), true, &wh), "C:\\q");
    }

    #[test]
    fn typescript_lookups() {
        let js = "/g/lib/node_modules/typescript/lib/tsserver.js";
        assert_eq!(global_tsserver("/g/bin/typescript-language-server", false, &|p| p == js).unwrap(), js);
        assert_eq!(global_tsserver("/g/bin/x", false, &|_| false), None);
        assert_eq!(global_tsserver("/g/bin/x", false, &|p| p == "/g/bin/node_modules/typescript/lib/tsserver.js").unwrap(), "/g/bin/node_modules/typescript/lib/tsserver.js");
        let ws = "/w/node_modules/typescript/lib/tsserver.js";
        assert_eq!(workspace_tsserver("/w/pkg", false, &|p| p == ws).unwrap(), ws);
        assert_eq!(workspace_tsserver("/w/pkg", false, &|_| false), None);
        assert_eq!(global_tsserver("C:\\g\\bin\\tsls.cmd", true, &|p| p == "C:\\g\\bin\\node_modules\\typescript\\lib\\tsserver.js").unwrap(), "C:\\g\\bin\\node_modules\\typescript\\lib\\tsserver.js");
    }

    #[test]
    fn real_path_resolves_links_and_missing_tails() {
        let d = tm_core::testing::real_path(&tm_core::testing::temp_dir("lsp-rp"));
        std::fs::create_dir(d.join("real")).unwrap();
        tm_core::testing::link_dir(&d.join("real"), &d.join("ln"));
        let s = |rel: &[&str]| rel.iter().fold(d.clone(), |p, part| p.join(part)).to_string_lossy().into_owned();
        assert_eq!(real_path(&s(&["ln"])), s(&["real"]));
        assert_eq!(real_path(&s(&["ln", "new", "f.txt"])), s(&["real", "new", "f.txt"]));
        assert_eq!(real_path(&s(&["real", "..", "x.txt"])), s(&["x.txt"]));
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        assert_eq!(real_path(root), root);
    }
}
