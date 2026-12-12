#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    // Git runs this same executable as its askpass / sequence-editor helper; answer and exit before any window exists.
    let argv: Vec<String> = std::env::args().collect();
    let env: std::collections::HashMap<String, String> = std::env::vars().collect();
    if let Some(code) = tm_git::run_helper(&argv, &env) {
        std::process::exit(code);
    }
    textmason_lib::run()
}
