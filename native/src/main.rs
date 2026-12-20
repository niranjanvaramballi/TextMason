// Release builds on Windows are GUI programs (no console window).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    let args = std::env::args_os().skip(1).map(std::path::PathBuf::from).collect();
    if let Err(e) = textmason_native::ui::run(args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
