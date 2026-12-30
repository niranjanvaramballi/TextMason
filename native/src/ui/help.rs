//! Print and the Help menu.
use super::workbench::Workbench;
use crate::document::Document;
use crate::form::Form;
use crate::services::Services;
use crate::theme::Theme;
use gpui::Context;
use std::path::PathBuf;

const NOTICES: &str = include_str!("../../../THIRD_PARTY_NOTICES.md");
/// More than this would keep a browser busy for minutes.
const MAX_PRINT_CHARS: usize = 20 << 20;

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The document as a web page that opens the print dialog: numbered lines in the colours of the light theme.
pub fn print_page(doc: &Document, when: &str) -> String {
    let t = Theme::light();
    let title = escape(&doc.title());
    let place = escape(&doc.path.as_ref().map_or_else(|| doc.title(), |p| p.to_string_lossy().into_owned()));
    let mut out = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{title}</title><style>body{{font:10pt Consolas,Menlo,\"DejaVu Sans Mono\",monospace;color:#000;margin:0;tab-size:{}}}.l{{white-space:pre-wrap;overflow-wrap:anywhere;break-inside:avoid;padding-left:5em;text-indent:-5em}}.n{{display:inline-block;width:4em;color:#999;text-align:right;margin-right:1em;text-indent:0}}@page{{margin:14mm}}header{{font:9pt sans-serif;border-bottom:1px solid #ccc;margin-bottom:6pt;padding-bottom:3pt}}</style><header>{place} — printed {when}</header>\n",
        doc.model.tab_size
    );
    let rope = doc.model.rope();
    let parsed = doc.syntax.as_ref().filter(|s| s.has_tree());
    for l in 0..doc.model.line_count() {
        let line = doc.model.line(l);
        let start = rope.line_to_byte(l);
        let spans = match (parsed, &doc.line_syntax) {
            (Some(s), _) => s.highlight_bytes(rope, start..start + line.len()),
            (None, Some(s)) => s.highlight(rope, l),
            _ => vec![],
        };
        out.push_str(&format!("<div class=\"l\"><span class=\"n\">{}</span>", l + 1));
        let mut at = 0;
        for (r, token) in spans {
            let (a, b) = (r.start.max(at), r.end.min(line.len()));
            let (Some(before), Some(part)) = (line.get(at..a), line.get(a..b)) else { continue };
            out.push_str(&escape(before));
            out.push_str(&format!("<span style=\"color:#{:06x}\">{}</span>", t.syntax.color(token), escape(part)));
            at = b;
        }
        out.push_str(&escape(line.get(at..).unwrap_or_default()));
        out.push_str("</div>\n");
    }
    out.push_str("<script>addEventListener('load',()=>print())</script>\n");
    out
}

/// Where the page for the browser is written; emptied at the next start.
pub(super) fn print_dir(services: &Services) -> PathBuf {
    tm_core::Host::user_data(services.host()).join("Print")
}

impl Workbench {
    /// GPUI cannot print, so the system's web browser does.
    pub fn print(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.state.doc() else { return };
        if d.doc.model.len_chars() > MAX_PRINT_CHARS {
            return self.report("This document is too large to print", true, cx);
        }
        let page = print_page(&d.doc, &chrono::Local::now().format("%x %X").to_string());
        let dir = print_dir(&self.services);
        let file = dir.join("print.html");
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&file, page)) {
            return self.report(format!("The page could not be prepared: {e}"), true, cx);
        }
        cx.open_with_system(&file);
        self.report("The page to print opens in your web browser", false, cx);
    }

    pub fn show_keyboard_reference(&mut self, cx: &mut Context<Self>) {
        let mut rows: Vec<(String, &'static str)> = self.shortcuts().into_iter().flat_map(|(t, keys)| keys.split(", ").filter(|k| !k.is_empty()).map(|k| (k.to_string(), t)).collect::<Vec<_>>()).collect();
        rows.sort_by(|a, b| a.1.cmp(b.1).then(a.0.cmp(&b.0)));
        let wide = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0) + 3;
        let text: String = rows.iter().map(|(k, t)| format!("{k}{}{t}\n", " ".repeat(wide - k.chars().count()))).collect();
        self.show_text("Keyboard Reference", &text, cx);
    }

    pub fn show_about(&mut self, cx: &mut Context<Self>) {
        let form = Form::new("About TextMason", "Close")
            .detail(format!("TextMason {}", env!("CARGO_PKG_VERSION")))
            .detail("Shape Your Text. Your Way.")
            .detail(format!("Native app for {} ({})", std::env::consts::OS, std::env::consts::ARCH))
            .detail("An original editor that brings together what modern code editors and classic Windows text editors do well. Drawn with GPUI (Apache-2.0).");
        drop(self.ask(form, cx));
    }

    pub fn show_third_party_notices(&mut self, cx: &mut Context<Self>) {
        self.show_text("Third-Party Notices", NOTICES, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_printed_page_has_numbers_colours_and_no_markup_of_the_text() {
        let d = Document::open("/x/<a>.rs".into(), "fn a() -> Vec<u8> {}\n// <b>&\n", "utf8".into(), false, "LF");
        let page = print_page(&d, "today");
        assert!(page.contains("<title>&lt;a&gt;.rs</title>") && page.contains("printed today"));
        assert!(page.contains("<span class=\"n\">2</span>") && page.contains("// &lt;b&gt;&amp;"));
        assert!(page.contains(">fn</span>") && !page.contains("Vec<u8>"), "{page}");
        assert_eq!(page.matches("<div class=\"l\">").count(), 3);
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "help_tests.rs"]
mod ui_tests;
