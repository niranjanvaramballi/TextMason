//! The text commands as pure functions: a string goes in, a string (or an error message) comes out. `ui::text_commands`
//! applies them to selections. Behaviour follows the tools of the web UI, including their edge cases.
pub mod convert;
pub mod hash;
pub mod json;
pub mod paragraphs;
pub mod replace;
pub mod sql;
pub mod tools;
pub mod xml;

/// The lines of `text`, and the line break they were separated by.
pub fn split_lines(text: &str) -> (Vec<&str>, &'static str) {
    let eol = if text.contains("\r\n") {
        "\r\n"
    } else if text.contains('\r') && !text.contains('\n') {
        "\r"
    } else {
        "\n"
    };
    let mut out = vec![];
    let mut rest = text;
    while let Some(i) = rest.find(['\r', '\n']) {
        out.push(&rest[..i]);
        rest = &rest[if rest[i..].starts_with("\r\n") { i + 2 } else { i + 1 }..];
    }
    out.push(rest);
    (out, eol)
}
