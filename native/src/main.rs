// Release builds on Windows are GUI programs (no console window).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // Git runs this same program to ask for passwords and to edit a rebase plan: answer and exit before any window
    let argv: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let env = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
    if let Some(code) = tm_git::run_helper(&argv, &env) {
        std::process::exit(code);
    }
    if let Err(e) = textmason_native::ui::run(argv.into_iter().skip(1).collect()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
