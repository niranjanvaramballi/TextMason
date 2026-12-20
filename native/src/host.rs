//! `tm_core::Host` for the native app: events go into a channel the GPUI side drains, settings live in the same folder
//! the Tauri app uses (so both apps share settings during the parallel build), and `ask` shows a native message box.
use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use serde_json::Value;
use std::path::{Path, PathBuf};
use tm_core::Host;

/// Tauri's bundle identifier: its app-data folder is `<data dir>/<identifier>`.
pub const IDENTIFIER: &str = "com.textmason.app";
const PORTABLE_MARKERS: [&str; 2] = ["portable", "TextMason.portable"];

pub type Event = (String, Value);

#[derive(Clone)]
pub struct NativeHost {
    events: UnboundedSender<Event>,
    user_data: PathBuf,
}

impl NativeHost {
    /// A host using the real settings folder, and the receiving end of its event channel.
    pub fn new() -> (Self, UnboundedReceiver<Event>) {
        let exe = std::env::current_exe().ok();
        let dir = resolve_user_data(tm_core::platform(), exe.as_deref(), |k| std::env::var(k).ok(), Path::is_file);
        Self::with_user_data(dir)
    }

    pub fn with_user_data(user_data: PathBuf) -> (Self, UnboundedReceiver<Event>) {
        let (tx, rx) = unbounded();
        (Self { events: tx, user_data }, rx)
    }
}

impl Host for NativeHost {
    fn emit(&self, channel: &str, payload: Value) {
        // a closed channel means the window is gone; nobody is left to tell
        let _ = self.events.unbounded_send((channel.to_string(), payload));
    }
    fn user_data(&self) -> PathBuf {
        let _ = std::fs::create_dir_all(&self.user_data);
        self.user_data.clone()
    }
    fn ask(&self, title: &str, detail: &str, buttons: &[&str]) -> usize {
        let shown = dialog_buttons(buttons);
        let kind = match shown.as_slice() {
            [a] => rfd::MessageButtons::OkCustom(a.clone()),
            [a, b] => rfd::MessageButtons::OkCancelCustom(a.clone(), b.clone()),
            [a, b, c, ..] => rfd::MessageButtons::YesNoCancelCustom(a.clone(), b.clone(), c.clone()),
            [] => rfd::MessageButtons::Ok,
        };
        let dialog = rfd::AsyncMessageDialog::new().set_title(title).set_description(detail).set_buttons(kind).set_level(rfd::MessageLevel::Info);
        // the async dialog hops to the UI thread itself where the OS requires it (macOS), so blocking here is safe
        let result = futures::executor::block_on(dialog.show());
        button_index(buttons, &shown, &result)
    }
}

/// Portable copies keep their data in `data` beside the executable, like the Tauri app.
pub fn portable_data_dir(exe: &Path, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let dir = exe.parent()?;
    PORTABLE_MARKERS.iter().any(|m| is_file(&dir.join(m))).then(|| dir.join("data"))
}

/// Tauri's `app_data_dir()` for a platform ("win32", "darwin", "linux"), from environment variables.
pub fn app_data_dir(platform: &str, env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = match platform {
        "win32" => var("APPDATA")?,
        "darwin" => var("HOME")?.join("Library").join("Application Support"),
        _ => var("XDG_DATA_HOME").filter(|p| p.is_absolute()).or_else(|| var("HOME").map(|h| h.join(".local").join("share")))?,
    };
    Some(base.join(IDENTIFIER))
}

pub fn resolve_user_data(platform: &str, exe: Option<&Path>, env: impl Fn(&str) -> Option<String>, is_file: impl Fn(&Path) -> bool) -> PathBuf {
    exe.and_then(|e| portable_data_dir(e, is_file))
        .or_else(|| app_data_dir(platform, env))
        .unwrap_or_else(|| std::env::temp_dir().join("TextMason"))
}

/// Message boxes offer at most three buttons; beyond that the first two and the last (the "close" answer) are shown.
pub fn dialog_buttons(buttons: &[&str]) -> Vec<String> {
    let pick: Vec<&str> = if buttons.len() > 3 { vec![buttons[0], buttons[1], buttons[buttons.len() - 1]] } else { buttons.to_vec() };
    pick.into_iter().map(String::from).collect()
}

/// Map the dialog's answer back to the caller's button index; anything unexpected is the last button.
pub fn button_index(buttons: &[&str], shown: &[String], result: &rfd::MessageDialogResult) -> usize {
    let last = buttons.len().saturating_sub(1);
    let label = match result {
        rfd::MessageDialogResult::Custom(s) => Some(s.as_str()),
        rfd::MessageDialogResult::Ok | rfd::MessageDialogResult::Yes => shown.first().map(String::as_str),
        rfd::MessageDialogResult::No => shown.get(1).map(String::as_str),
        rfd::MessageDialogResult::Cancel => None,
    };
    label.and_then(|l| buttons.iter().position(|b| *b == l)).unwrap_or(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rfd::MessageDialogResult as R;

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn app_data_dir_matches_tauri_per_platform() {
        assert_eq!(app_data_dir("win32", env(&[("APPDATA", "C:\\Users\\a\\AppData\\Roaming")])), Some(PathBuf::from("C:\\Users\\a\\AppData\\Roaming").join(IDENTIFIER)));
        assert_eq!(app_data_dir("darwin", env(&[("HOME", "/Users/a")])), Some(PathBuf::from("/Users/a/Library/Application Support").join(IDENTIFIER)));
        assert_eq!(app_data_dir("linux", env(&[("HOME", "/home/a")])), Some(PathBuf::from("/home/a/.local/share").join(IDENTIFIER)));
        // "/x" is only an absolute path on Unix hosts, so this case can't be checked from Windows
        #[cfg(not(windows))]
        assert_eq!(app_data_dir("linux", env(&[("HOME", "/home/a"), ("XDG_DATA_HOME", "/x")])), Some(PathBuf::from("/x").join(IDENTIFIER)));
        assert_eq!(app_data_dir("linux", env(&[("HOME", "/home/a"), ("XDG_DATA_HOME", "rel")])), Some(PathBuf::from("/home/a/.local/share").join(IDENTIFIER)));
        assert_eq!(app_data_dir("win32", env(&[("APPDATA", "")])), None);
        assert_eq!(app_data_dir("linux", env(&[])), None);
    }

    #[test]
    fn portable_marker_wins_then_app_data_then_temp() {
        let exe = Path::new("/apps/tm/textmason-native");
        let marker = |p: &Path| p == Path::new("/apps/tm/portable");
        assert_eq!(resolve_user_data("linux", Some(exe), env(&[("HOME", "/h")]), marker), PathBuf::from("/apps/tm/data"));
        assert_eq!(resolve_user_data("linux", Some(exe), env(&[("HOME", "/h")]), |_| false), PathBuf::from("/h/.local/share").join(IDENTIFIER));
        assert_eq!(resolve_user_data("linux", None, env(&[]), |_| true), std::env::temp_dir().join("TextMason"));
        assert_eq!(portable_data_dir(Path::new("/"), |_| true), None);
        assert_eq!(portable_data_dir(Path::new("/a/TextMason.exe"), |p| p.ends_with("TextMason.portable")), Some(PathBuf::from("/a/data")));
    }

    #[test]
    fn dialog_buttons_and_answers() {
        assert_eq!(dialog_buttons(&["Save", "Don't Save", "Cancel"]), ["Save", "Don't Save", "Cancel"]);
        let four = ["A", "B", "C", "Close"];
        let shown = dialog_buttons(&four);
        assert_eq!(shown, ["A", "B", "Close"]);
        assert_eq!(button_index(&four, &shown, &R::Custom("B".into())), 1);
        assert_eq!(button_index(&four, &shown, &R::Custom("Close".into())), 3);
        assert_eq!(button_index(&four, &shown, &R::Custom("?".into())), 3);
        assert_eq!(button_index(&four, &shown, &R::Ok), 0);
        assert_eq!(button_index(&four, &shown, &R::Yes), 0);
        assert_eq!(button_index(&four, &shown, &R::No), 1);
        assert_eq!(button_index(&four, &shown, &R::Cancel), 3);
        assert_eq!(button_index(&[], &[], &R::Ok), 0);
    }

    #[test]
    fn events_reach_the_receiver_and_user_data_is_created() {
        let dir = tm_core::testing::temp_dir("native-host").join("ud");
        let (h, mut rx) = NativeHost::with_user_data(dir.clone());
        h.emit("fs:changed", serde_json::json!({"path": "x"}));
        assert_eq!(rx.try_recv().unwrap(), ("fs:changed".to_string(), serde_json::json!({"path": "x"})));
        assert_eq!(h.user_data(), dir);
        assert!(dir.is_dir());
        drop(rx);
        h.emit("ignored", Value::Null);
        let (real, _rx) = NativeHost::new();
        assert!(real.user_data.ends_with(IDENTIFIER) || real.user_data.ends_with("data") || real.user_data.ends_with("TextMason"));
    }
}
