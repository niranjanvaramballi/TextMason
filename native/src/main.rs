// Release builds on Windows are GUI programs (no console window).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    // cargo xtask looks for this text to keep test builds out of the installers
    #[cfg(feature = "test-support")]
    eprintln!("TEXTMASON_TEST_SUPPORT build, not for release");
    // Git runs this same program to ask for passwords and to edit a rebase plan: answer and exit before any window
    let argv: Vec<String> = std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect();
    let env = std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
    if let Some(code) = tm_git::run_helper(&argv, &env) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    enable_ctrl_c_for_children();
    if let Err(e) = textmason_native::ui::run(argv.into_iter().skip(1).collect()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

/// A program started with Ctrl+C disabled (some launchers and CI services do this) passes that on to every child, and
/// then Ctrl+C in the terminal cannot stop a running command. Turn it on again, so terminals inherit it.
#[cfg(windows)]
fn enable_ctrl_c_for_children() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    // SAFETY: a documented Win32 call with a null handler; it only changes this process's Ctrl+C flag
    unsafe { SetConsoleCtrlHandler(None, 0) };
}
