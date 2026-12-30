//! Markdown preview beside the editor: follows the document while it is edited. HTML pages open in the system
//! browser, because this window has no web view.
use super::diff_pane::bar;
use super::editor_element::hex;
use super::features::action_button;
use super::markdown_view::{self, open_web, Style};
use super::panes;
use super::workbench::Workbench;
use crate::markdown::{parse, plain, Block};
use gpui::prelude::*;
use gpui::{div, list, px, AnyElement, App, Context, Entity, ListAlignment, ListOffset, ListState, WeakEntity, Window};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

const TEXT_SIZE: f32 = 15.0;

pub struct PreviewPane {
    wb: WeakEntity<Workbench>,
    /// The document that is shown, and the version of its text.
    pub source: u64,
    version: Option<u64>,
    name: String,
    path: Option<PathBuf>,
    pub blocks: Rc<Vec<Block>>,
    pub closed: bool,
    list: ListState,
}

/// The anchor of a heading, the way GitHub makes it: lower case, no punctuation, dashes for spaces.
fn anchor(heading: &str) -> String {
    heading.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// `%20` and the like, for links to files.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Without `.` and `..`, so that a file is found again among the open ones.
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

impl PreviewPane {
    fn new(wb: WeakEntity<Workbench>, source: u64) -> Self {
        Self { wb, source, version: None, name: String::new(), path: None, blocks: Rc::default(), closed: false, list: ListState::new(0, ListAlignment::Top, px(400.)) }
    }

    /// New text; blocks that stayed the same keep their measured height, so the preview does not jump.
    fn show(&mut self, text: &str) {
        let new = parse(text);
        let old = &self.blocks;
        let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let tail = old[same..].iter().rev().zip(new[same..].iter().rev()).take_while(|(a, b)| a == b).count();
        self.list.splice(same..old.len() - tail, new.len() - same - tail);
        self.blocks = Rc::new(new);
    }

    pub fn follow_link(&mut self, link: &str, cx: &mut Context<Self>) {
        if let Some(a) = link.strip_prefix('#') {
            let wanted = unescape(a).to_lowercase();
            if let Some(i) = self.blocks.iter().position(|b| matches!(b, Block::Heading(..) if anchor(&plain(std::slice::from_ref(b))) == wanted)) {
                self.list.scroll_to(ListOffset { item_ix: i, offset_in_item: px(0.) });
                cx.notify();
            }
            return;
        }
        let is_drive = link.as_bytes().get(1) == Some(&b':');
        if link.contains(':') && !is_drive {
            return open_web(link, cx);
        }
        let file = unescape(link.split(['#', '?']).next().unwrap_or(link));
        let Some(folder) = self.path.as_ref().and_then(|p| p.parent()) else { return };
        let (target, wb) = (folder.join(&file), self.wb.clone());
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| {
                if target.is_file() {
                    w.open_path(tidy(&target), cx);
                } else {
                    w.report(format!("File not found: {file}"), true, cx);
                }
            });
        });
    }
}

impl Render for PreviewPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        let wb = self.wb.clone();
        let head = bar(&t)
            .child("Preview")
            .child(div().flex_1().min_w_0().overflow_hidden().px_2().text_color(hex(t.muted)).child(format!("{} · live", self.name)))
            .child(action_button("preview-close", "Close", false, &t).on_click(move |_, _, cx| {
                let wb = wb.clone();
                cx.defer(move |cx| {
                    let _ = wb.update(cx, |w, cx| {
                        w.tools.preview = None;
                        cx.notify();
                    });
                });
            }));
        let root = div().id("preview").flex_1().min_w_0().min_h_0().flex().flex_col().bg(hex(t.bg)).border_l_1().border_color(hex(t.border)).child(head);
        if self.closed {
            return root.child(div().p_3().text_color(hex(t.muted)).child("Source document closed."));
        }
        let me = cx.weak_entity();
        let style = Style {
            theme: t,
            size: TEXT_SIZE,
            on_link: Rc::new(move |link, _, cx| {
                let _ = me.update(cx, |p, cx| p.follow_link(link, cx));
            }),
            base: self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf),
        };
        let blocks = self.blocks.clone();
        let item = move |i: usize, _: &mut Window, _: &mut App| -> AnyElement {
            let drawn = blocks.get(i).map(|b| markdown_view::render(std::slice::from_ref(b), &style)).unwrap_or_default();
            div().id(("preview-block", i)).px_6().py(px(6.)).children(drawn).into_any_element()
        };
        root.child(list(self.list.clone(), item).flex_1().min_h_0().py_2().text_size(px(TEXT_SIZE)).text_color(hex(t.fg)))
    }
}

/// What a preview can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Markdown,
    Html,
}

fn kind(language: &str, path: Option<&Path>) -> Option<Kind> {
    let ext = path.and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if language == "html" || ext == "html" || ext == "htm" {
        Some(Kind::Html)
    } else if language == "markdown" || ext == "md" || ext == "markdown" {
        Some(Kind::Markdown)
    } else {
        None
    }
}

impl Workbench {
    /// Open the preview of the active document, or close it when it already shows that document.
    pub fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        let doc = self.state.doc().filter(|_| self.pane_in_front().is_none());
        let Some((id, kind, path, dirty)) = doc.and_then(|d| Some((d.id, kind(&d.doc.mode.id, d.doc.path.as_deref())?, d.doc.path.clone(), d.doc.is_dirty()))) else {
            return self.report("Preview supports Markdown and HTML documents.", true, cx);
        };
        if kind == Kind::Html {
            let Some(path) = path else { return self.report("Save the page first: HTML pages are shown in the system browser, which opens files.", true, cx) };
            cx.open_url(&tm_lsp::path_to_uri(&path.to_string_lossy()));
            let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
            let unsaved = if dirty { ", without the changes that are not saved yet" } else { "" };
            return self.report(format!("There is no web view in this window, so {name} was opened in the system browser{unsaved}."), false, cx);
        }
        if self.tools.preview.take_if(|p| p.read(cx).source == id).is_none() {
            let wb = cx.entity().downgrade();
            self.tools.preview = Some(cx.new(|_| PreviewPane::new(wb, id)));
        }
        cx.notify();
    }

    /// Per frame: the preview shows the text as it is now.
    pub(super) fn preview_sync(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.tools.preview.clone() else { return };
        let (source, version, closed) = p.read_with(cx, |p, _| (p.source, p.version, p.closed));
        let Some(d) = self.state.docs.iter().find(|d| d.id == source) else {
            if !closed {
                p.update(cx, |p, cx| {
                    p.closed = true;
                    cx.notify();
                });
            }
            return;
        };
        let now = d.doc.model.version();
        if version == Some(now) && p.read(cx).path == d.doc.path {
            return;
        }
        let (text, name, path) = (d.doc.model.text(), d.doc.title(), d.doc.path.clone());
        p.update(cx, |p, cx| {
            p.version = Some(now);
            p.name = name;
            p.path = path;
            p.show(&text);
            cx.notify();
        });
    }

    /// The preview, unless something else than documents fills the window.
    pub(super) fn preview_view(&self) -> Option<Entity<PreviewPane>> {
        self.tools.preview.clone().filter(|_| self.pane_in_front().is_none() && !self.features.settings.model.open)
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "preview_tests.rs"]
mod tests;
