//! Stand-in for the TextMason executable in tests: Git starts it as askpass program and rebase editor.
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let env = std::env::vars().collect();
    std::process::exit(tm_git::run_helper(&args, &env).unwrap_or(2));
}
