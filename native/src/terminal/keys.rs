//! Keyboard input for the terminal: which keystrokes the terminal takes, the bytes each one sends to the shell, and
//! how pasted text is framed. Pure functions over a small key description, so every platform's mapping is tested
//! on any machine.

/// A keystroke as GPUI reports it, reduced to what the mapping needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Key<'a> {
    /// GPUI's key name: "a", "enter", "up", "f5", "`" …
    pub key: &'a str,
    /// The text the key types, when it types any.
    pub key_char: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Cmd on macOS, the Windows key elsewhere.
    pub platform: bool,
}

/// What the terminal does with a keystroke.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyAction {
    /// Send these bytes to the shell.
    Send(Vec<u8>),
    Copy,
    Paste,
    /// Copy when text is selected, otherwise send ^C.
    CopyOrInterrupt,
    Clear,
    /// Leave it to the workbench's key bindings (command palette, toggling the panel, …).
    PassThrough,
    /// Typed text: it arrives through the text input handler (so IME and dead keys work).
    Text,
}

/// Workbench shortcuts that keep working while the terminal has focus (everything else goes to the shell).
const PASS_PC: [&str; 9] = ["ctrl-shift-p", "ctrl-p", "ctrl-j", "f1", "ctrl-`", "ctrl-shift-`", "ctrl-tab", "ctrl-shift-tab", "ctrl-shift-g"];

fn stroke(k: &Key) -> String {
    let mut s = String::new();
    for (on, name) in [(k.ctrl, "ctrl-"), (k.alt, "alt-"), (k.shift, "shift-"), (k.platform, "cmd-")] {
        if on {
            s.push_str(name);
        }
    }
    s.push_str(k.key);
    s
}

/// Decide what a keystroke means in the terminal. `mac` selects macOS conventions (Cmd+C/V, Option types characters);
/// `windows` makes plain Ctrl+V paste as in Windows Terminal.
pub fn classify(k: &Key, mac: bool, windows: bool, app_cursor: bool) -> KeyAction {
    let s = stroke(k);
    if mac && k.platform {
        return match k.key {
            "c" => KeyAction::Copy,
            "v" => KeyAction::Paste,
            "k" => KeyAction::Clear,
            _ => KeyAction::PassThrough,
        };
    }
    if PASS_PC.contains(&s.as_str()) || (!mac && k.platform) {
        return KeyAction::PassThrough;
    }
    if !mac && k.ctrl && k.shift && !k.alt {
        match k.key {
            "c" => return KeyAction::Copy,
            "v" => return KeyAction::Paste,
            _ => {}
        }
    }
    if k.shift && !k.ctrl && !k.alt && k.key == "insert" {
        return KeyAction::Paste;
    }
    if k.ctrl && !k.shift && !k.alt && k.key == "c" {
        return KeyAction::CopyOrInterrupt;
    }
    if windows && k.ctrl && !k.shift && !k.alt && k.key == "v" {
        return KeyAction::Paste;
    }
    match encode(k, mac, app_cursor) {
        Some(b) => KeyAction::Send(b),
        None => KeyAction::Text,
    }
}

/// xterm's modifier parameter: 1 + Shift + 2·Alt + 4·Ctrl.
fn modifier(k: &Key) -> u8 {
    1 + k.shift as u8 + 2 * k.alt as u8 + 4 * k.ctrl as u8
}

/// The bytes for a non-text key, or for a character typed with Ctrl (or Alt as Meta). `None` = plain text.
pub fn encode(k: &Key, mac: bool, app_cursor: bool) -> Option<Vec<u8>> {
    let m = modifier(k);
    let esc = |s: &str| Some(s.as_bytes().to_vec());
    let cursor = |c: char| {
        if m > 1 {
            esc(&format!("\x1b[1;{m}{c}"))
        } else if app_cursor {
            esc(&format!("\x1bO{c}"))
        } else {
            esc(&format!("\x1b[{c}"))
        }
    };
    let tilde = |n: u8| if m > 1 { esc(&format!("\x1b[{n};{m}~")) } else { esc(&format!("\x1b[{n}~")) };
    let ss3 = |c: char| if m > 1 { esc(&format!("\x1b[1;{m}{c}")) } else { esc(&format!("\x1bO{c}")) };
    let meta = |b: &[u8]| if k.alt { [&[0x1b][..], b].concat() } else { b.to_vec() };
    match k.key {
        "up" => return cursor('A'),
        "down" => return cursor('B'),
        "right" => return cursor('C'),
        "left" => return cursor('D'),
        "home" => return cursor('H'),
        "end" => return cursor('F'),
        "insert" => return tilde(2),
        "delete" => return tilde(3),
        "pageup" => return tilde(5),
        "pagedown" => return tilde(6),
        "f1" => return ss3('P'),
        "f2" => return ss3('Q'),
        "f3" => return ss3('R'),
        "f4" => return ss3('S'),
        "f5" => return tilde(15),
        "f6" => return tilde(17),
        "f7" => return tilde(18),
        "f8" => return tilde(19),
        "f9" => return tilde(20),
        "f10" => return tilde(21),
        "f11" => return tilde(23),
        "f12" => return tilde(24),
        "enter" => return Some(meta(b"\r")),
        "escape" => return Some(meta(b"\x1b")),
        "tab" if k.shift => return esc("\x1b[Z"),
        "tab" => return Some(meta(b"\t")),
        "backspace" if k.ctrl => return Some(meta(b"\x08")),
        "backspace" => return Some(meta(b"\x7f")),
        "space" if k.ctrl => return Some(meta(b"\0")),
        "space" if k.alt && !mac => return Some(meta(b" ")),
        _ => {}
    }
    if k.ctrl {
        let c = k.key.chars().next().filter(|_| k.key.chars().count() == 1)?;
        let code = match c {
            'a'..='z' => c as u8 - b'a' + 1,
            '@' | '2' | ' ' => 0,
            '[' | '3' => 0x1b,
            '\\' | '4' => 0x1c,
            ']' | '5' => 0x1d,
            '^' | '6' => 0x1e,
            '_' | '-' | '/' | '7' => 0x1f,
            '8' | '?' => 0x7f,
            _ => return None,
        };
        return Some(meta(&[code]));
    }
    // Option on macOS types characters (é, ü …), so only elsewhere is Alt the Meta prefix
    if k.alt && !mac {
        let text = k.key_char.map(str::to_string).or_else(|| (k.key.chars().count() == 1).then(|| k.key.to_string()))?;
        return Some(meta(text.as_bytes()));
    }
    None
}

/// Text to send for a paste: line breaks become carriage returns (what Enter sends), and with bracketed paste the
/// text is framed so the shell does not run it line by line. Escape characters are removed so pasted text cannot
/// end the bracket early or inject control sequences.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let clean: String = text.replace("\r\n", "\r").replace('\n', "\r").chars().filter(|c| *c != '\x1b').collect();
    if bracketed { format!("\x1b[200~{clean}\x1b[201~").into_bytes() } else { clean.into_bytes() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(key: &str) -> Key<'_> {
        Key { key, ..Key::default() }
    }
    fn send(s: &str) -> KeyAction {
        KeyAction::Send(s.as_bytes().to_vec())
    }

    #[test]
    fn named_keys_and_cursor_modes() {
        assert_eq!(encode(&k("up"), false, false), Some(b"\x1b[A".to_vec()));
        assert_eq!(encode(&k("up"), false, true), Some(b"\x1bOA".to_vec()));
        assert_eq!(encode(&k("left"), false, true), Some(b"\x1bOD".to_vec()));
        assert_eq!(encode(&Key { ctrl: true, ..k("right") }, false, true), Some(b"\x1b[1;5C".to_vec()));
        assert_eq!(encode(&Key { shift: true, ..k("home") }, false, false), Some(b"\x1b[1;2H".to_vec()));
        assert_eq!(encode(&k("end"), false, false), Some(b"\x1b[F".to_vec()));
        assert_eq!(encode(&k("delete"), false, false), Some(b"\x1b[3~".to_vec()));
        assert_eq!(encode(&Key { alt: true, ..k("pageup") }, false, false), Some(b"\x1b[5;3~".to_vec()));
        assert_eq!(encode(&k("insert"), false, false), Some(b"\x1b[2~".to_vec()));
        assert_eq!(encode(&k("pagedown"), false, false), Some(b"\x1b[6~".to_vec()));
        assert_eq!(encode(&k("f1"), false, false), Some(b"\x1bOP".to_vec()));
        assert_eq!(encode(&Key { shift: true, ..k("f2") }, false, false), Some(b"\x1b[1;2Q".to_vec()));
        let tildes = [("f3", "\x1bOR"), ("f4", "\x1bOS"), ("f5", "\x1b[15~"), ("f6", "\x1b[17~"), ("f7", "\x1b[18~"), ("f8", "\x1b[19~"), ("f9", "\x1b[20~"), ("f10", "\x1b[21~"), ("f11", "\x1b[23~"), ("f12", "\x1b[24~")];
        for (key, seq) in tildes {
            assert_eq!(encode(&k(key), false, false), Some(seq.as_bytes().to_vec()), "{key}");
        }
        assert_eq!(encode(&k("down"), false, false), Some(b"\x1b[B".to_vec()));
    }

    #[test]
    fn control_keys_and_meta() {
        assert_eq!(encode(&k("enter"), false, false), Some(b"\r".to_vec()));
        assert_eq!(encode(&Key { alt: true, ..k("enter") }, false, false), Some(b"\x1b\r".to_vec()));
        assert_eq!(encode(&k("backspace"), false, false), Some(b"\x7f".to_vec()));
        assert_eq!(encode(&Key { ctrl: true, ..k("backspace") }, false, false), Some(b"\x08".to_vec()));
        assert_eq!(encode(&k("tab"), false, false), Some(b"\t".to_vec()));
        assert_eq!(encode(&Key { shift: true, ..k("tab") }, false, false), Some(b"\x1b[Z".to_vec()));
        assert_eq!(encode(&k("escape"), false, false), Some(b"\x1b".to_vec()));
        assert_eq!(encode(&Key { ctrl: true, ..k("a") }, false, false), Some(vec![1]));
        assert_eq!(encode(&Key { ctrl: true, ..k("z") }, false, false), Some(vec![26]));
        assert_eq!(encode(&Key { ctrl: true, alt: true, ..k("x") }, false, false), Some(vec![0x1b, 24]));
        assert_eq!(encode(&Key { ctrl: true, ..k("space") }, false, false), Some(vec![0]));
        assert_eq!(encode(&Key { ctrl: true, ..k("[") }, false, false), Some(vec![0x1b]));
        assert_eq!(encode(&Key { ctrl: true, ..k("\\") }, false, false), Some(vec![0x1c]));
        assert_eq!(encode(&Key { ctrl: true, ..k("]") }, false, false), Some(vec![0x1d]));
        assert_eq!(encode(&Key { ctrl: true, ..k("6") }, false, false), Some(vec![0x1e]));
        assert_eq!(encode(&Key { ctrl: true, ..k("/") }, false, false), Some(vec![0x1f]));
        assert_eq!(encode(&Key { ctrl: true, ..k("8") }, false, false), Some(vec![0x7f]));
        assert_eq!(encode(&Key { ctrl: true, ..k("2") }, false, false), Some(vec![0]));
        assert_eq!(encode(&Key { ctrl: true, ..k(";") }, false, false), None);
        assert_eq!(encode(&Key { ctrl: true, ..k("f13x") }, false, false), None);
        assert_eq!(encode(&Key { alt: true, key_char: Some("b"), ..k("b") }, false, false), Some(b"\x1bb".to_vec()));
        assert_eq!(encode(&Key { alt: true, ..k("b") }, false, false), Some(b"\x1bb".to_vec()));
        assert_eq!(encode(&Key { alt: true, ..k("space") }, false, false), Some(b"\x1b ".to_vec()));
        // macOS: Option composes characters, which arrive as text
        assert_eq!(encode(&Key { alt: true, key_char: Some("∫"), ..k("b") }, true, false), None);
        assert_eq!(encode(&Key { key_char: Some("a"), ..k("a") }, false, false), None);
        assert_eq!(encode(&Key { key_char: Some(" "), ..k("space") }, false, false), None);
    }

    #[test]
    fn classify_per_platform() {
        let ctrl_c = Key { ctrl: true, ..k("c") };
        assert_eq!(classify(&ctrl_c, false, false, false), KeyAction::CopyOrInterrupt);
        assert_eq!(classify(&Key { shift: true, ..ctrl_c.clone() }, false, false, false), KeyAction::Copy);
        assert_eq!(classify(&Key { ctrl: true, shift: true, ..k("v") }, false, false, false), KeyAction::Paste);
        assert_eq!(classify(&Key { ctrl: true, ..k("v") }, false, true, false), KeyAction::Paste);
        assert_eq!(classify(&Key { ctrl: true, ..k("v") }, false, false, false), send("\x16"));
        assert_eq!(classify(&Key { shift: true, ..k("insert") }, false, false, false), KeyAction::Paste);
        assert_eq!(classify(&Key { platform: true, ..k("c") }, true, false, false), KeyAction::Copy);
        assert_eq!(classify(&Key { platform: true, ..k("v") }, true, false, false), KeyAction::Paste);
        assert_eq!(classify(&Key { platform: true, ..k("k") }, true, false, false), KeyAction::Clear);
        assert_eq!(classify(&Key { platform: true, shift: true, ..k("p") }, true, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&Key { platform: true, ..k("l") }, false, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&Key { ctrl: true, shift: true, ..k("p") }, false, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&Key { ctrl: true, ..k("`") }, false, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&Key { ctrl: true, ..k("`") }, true, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&k("f1"), false, false, false), KeyAction::PassThrough);
        // Quick Open and Toggle Panel, which hides the panel the terminal is in
        assert_eq!(classify(&Key { ctrl: true, ..k("p") }, false, false, false), KeyAction::PassThrough);
        assert_eq!(classify(&Key { ctrl: true, ..k("j") }, false, true, false), KeyAction::PassThrough);
        // editor shortcuts that are shell keys stay in the shell
        assert_eq!(classify(&Key { ctrl: true, shift: true, ..k("k") }, false, false, false), send("\x0b"));
        assert_eq!(classify(&Key { ctrl: true, ..k("b") }, false, false, false), send("\x02"));
        assert_eq!(classify(&k("up"), false, false, true), send("\x1bOA"));
        assert_eq!(classify(&Key { key_char: Some("x"), ..k("x") }, false, false, false), KeyAction::Text);
        assert_eq!(stroke(&Key { ctrl: true, alt: true, shift: true, platform: true, ..k("q") }), "ctrl-alt-shift-cmd-q");
    }

    #[test]
    fn paste_is_framed_and_sanitized() {
        assert_eq!(paste_bytes("a\nb\r\nc", false), b"a\rb\rc".to_vec());
        assert_eq!(paste_bytes("ls\n", true), b"\x1b[200~ls\r\x1b[201~".to_vec());
        assert_eq!(paste_bytes("x\x1b[201~rm -rf /\n", true), b"\x1b[200~x[201~rm -rf /\r\x1b[201~".to_vec());
    }
}
