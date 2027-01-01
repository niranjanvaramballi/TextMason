//! `cargo xtask <command>`: what is needed to turn the native app into installers. See docs/BUILD.md.
mod build;
mod check;
mod extension;
mod notices;
mod package;
mod portable;
mod publish;

use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

const USAGE: &str = "cargo xtask <command>

  package [--target <triple>] [--version <v>] [--no-build]
      builds the app and every installer for this system into target/<triple>/package/bundle, and checks them
      --version  number the installers differently from Cargo.toml, to try an upgrade before a release
      --no-build use the executable of the last build
  check <executable> [--expect-hooks]
      no test code, no paths of the build machine, no missing runtime, under 50 MB; --expect-hooks: is a test build
  sizes <folder>
      every installer in the folder is under 50 MB
  publish <folder>
      puts the installers in the folder into releases/<version>/ in place of older ones, and stages that in Git
  notices [--check]
      writes THIRD_PARTY_NOTICES.md, and fails on a licence that is not allowed; --check: only fails if the file would change
  extension <ext.zip> | --pack <folder> --out <ext.zip>, --download <url> [--homepage <url>] [--icon <url>] [--index <file>]
      packages an extension and prints its marketplace entry, or puts it into an index (docs/marketplace/README.md)";

/// The bundler reports its steps through `log`.
struct Printer;

impl log::Log for Printer {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Info
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{}: {}", r.level().as_str().to_lowercase(), r.args());
        }
    }
    fn flush(&self) {}
}

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().map(Path::to_path_buf).unwrap_or_default()
}

/// The version of the workspace, from its Cargo.toml.
pub fn version() -> Result<String> {
    let text = std::fs::read_to_string(root().join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
    let section = text.split("[workspace.package]").nth(1).ok_or("Cargo.toml has no [workspace.package]")?;
    let line = section.lines().find_map(|l| l.strip_prefix("version = ")).ok_or("Cargo.toml has no workspace version")?;
    Ok(line.trim().trim_matches('"').to_string())
}

/// Takes `--name value` out of the arguments.
fn option(args: &mut Vec<String>, name: &str) -> Result<Option<String>> {
    let Some(i) = args.iter().position(|a| a == name) else { return Ok(None) };
    args.remove(i);
    if args.get(i).is_some_and(|v| !v.starts_with("--")) { Ok(Some(args.remove(i))) } else { Err(format!("{name} needs a value")) }
}

/// Takes `--name` out of the arguments.
fn flag(args: &mut Vec<String>, name: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != name);
    args.len() < before
}

fn run(mut args: Vec<String>) -> Result<()> {
    if args.is_empty() {
        return Err(USAGE.into());
    }
    let command = args.remove(0);
    if command == "extension" {
        return extension::run(args);
    }
    let (target, number) = (option(&mut args, "--target")?, option(&mut args, "--version")?);
    let (no_build, hooks) = (flag(&mut args, "--no-build"), flag(&mut args, "--expect-hooks"));
    let only_check = flag(&mut args, "--check");
    match (command.as_str(), args.as_slice()) {
        ("package", []) => {
            let target = target.map_or_else(build::host_triple, Ok)?;
            let exe = build::executable(&target);
            if !no_build {
                build::build(&target)?;
            }
            check::executable(&exe)?;
            package::package(&target, &exe, &number.map_or_else(version, Ok)?)
        }
        ("check", [exe]) if hooks => check::is_test_build(Path::new(exe)),
        ("check", [exe]) => check::executable(Path::new(exe)),
        ("sizes", [dir]) => check::sizes(Path::new(dir)),
        ("publish", [dir]) => publish::publish(&root(), Path::new(dir), &version()?),
        ("notices", []) => notices::notices(only_check),
        _ => Err(USAGE.into()),
    }
}

fn main() {
    let _ = log::set_logger(&Printer).map(|()| log::set_max_level(log::LevelFilter::Info));
    if let Err(e) = run(std::env::args().skip(1).collect()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let mut a: Vec<String> = ["package", "--target", "t", "--no-build"].map(String::from).into();
        assert_eq!(option(&mut a, "--target").unwrap().as_deref(), Some("t"));
        assert!(flag(&mut a, "--no-build") && !flag(&mut a, "--no-build"));
        assert_eq!(a, ["package"]);
        a.push("--version".into());
        assert!(option(&mut a, "--version").is_err());
        assert!(run(vec![]).is_err() && run(vec!["package".into(), "extra".into()]).is_err());
    }

    #[test]
    fn version_is_read_from_the_workspace() {
        assert_eq!(version().unwrap().split('.').count(), 3);
    }
}
