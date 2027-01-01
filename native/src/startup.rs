//! When the window cannot open (usually no working graphics driver), say so where a user who clicked an icon sees it.
use std::sync::atomic::{AtomicBool, Ordering};

static STARTING: AtomicBool = AtomicBool::new(false);
const TITLE: &str = "TextMason could not start";

fn text(platform: &str, reason: &str) -> String {
    let needs = match platform {
        "win32" => "TextMason draws with Direct3D 11. Install the current driver of your graphics card, or restart the computer if one was just installed.",
        "darwin" => "TextMason draws with Metal, which this Mac or virtual machine does not offer.",
        _ => "TextMason draws with Vulkan or OpenGL. Install the driver of your graphics card; mesa-vulkan-drivers also works without one.",
    };
    // the reason can hold a whole chain of technical errors
    let short: String = reason.chars().take(600).collect();
    format!("The window could not be opened.\n\n{needs}\n\nDetails: {short}")
}

fn has_desktop(platform: &str, env: impl Fn(&str) -> bool) -> bool {
    platform != "linux" || env("DISPLAY") || env("WAYLAND_DISPLAY")
}

fn is_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Without a display GPUI would run on without a window, and take the files of later starts.
pub fn need_desktop() -> Result<(), String> {
    if has_desktop(tm_core::platform(), is_set) { Ok(()) } else { Err("TextMason needs a graphical desktop: neither DISPLAY nor WAYLAND_DISPLAY is set".into()) }
}

/// Until [`done`], a panic is a failed start: GPUI has no other way to report a missing graphics driver on Windows and
/// macOS.
pub fn watch() {
    STARTING.store(true, Ordering::Relaxed);
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        usual(info);
        if STARTING.swap(false, Ordering::Relaxed) {
            let p = info.payload();
            show(p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied()).unwrap_or("unknown"));
        }
    }));
}

/// The window is open.
pub fn done() {
    STARTING.store(false, Ordering::Relaxed);
}

/// The window did not open: tell the user and wait until the message was read.
pub fn failed(reason: &str) {
    done();
    eprintln!("{TITLE}: {reason}");
    show(reason);
}

#[cfg(any(windows, target_os = "macos"))]
fn show(reason: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title(TITLE).set_description(text(tm_core::platform(), reason)).show();
}

/// There is no message box of the system on Linux: the first of the usual helpers that is installed shows it.
#[cfg(not(any(windows, target_os = "macos")))]
fn show(reason: &str) {
    let text = text("linux", reason);
    helpers(&text).into_iter().any(|args| std::process::Command::new(args[0]).args(&args[1..]).status().is_ok());
}

#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn helpers(text: &str) -> [Vec<&str>; 4] {
    [vec!["zenity", "--error", "--no-markup", "--title", TITLE, "--text", text], vec!["kdialog", "--title", TITLE, "--error", text], vec!["xmessage", "-center", text], vec!["notify-send", TITLE, text]]
}

/// A program started with Ctrl+C disabled (some launchers and CI services do this) passes that on to every child, and
/// then Ctrl+C in the terminal cannot stop a running command. Turn it on again, so terminals inherit it.
#[cfg(windows)]
pub fn enable_ctrl_c_for_children() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    // SAFETY: a documented Win32 call with a null handler; it only changes this process's Ctrl+C flag
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_linux_can_lack_a_desktop() {
        assert!(has_desktop("linux", |v| v == "DISPLAY") && has_desktop("linux", |v| v == "WAYLAND_DISPLAY"));
        assert!(!has_desktop("linux", |_| false));
        assert!(has_desktop("win32", |_| false) && has_desktop("darwin", |_| false));
    }

    #[test]
    fn says_what_is_missing_on_each_system() {
        assert!(text("win32", "x").contains("Direct3D 11") && text("darwin", "x").contains("Metal") && text("linux", "x").contains("mesa-vulkan-drivers"));
        let long = text("linux", &"é".repeat(5000));
        assert!(long.contains("Details: é") && long.chars().count() < 900);
        assert!(helpers("t").iter().all(|a| a.contains(&"t") && a.len() > 2));
    }
}
