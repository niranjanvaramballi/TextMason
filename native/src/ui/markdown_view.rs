//! Draws [`crate::markdown`] blocks with GPUI. Links call back; images are drawn by the caller's loader or named.
use super::editor_element::{hex, mono_font};
use crate::markdown::{Block, Run};
use crate::syntax::{Language, Syntax};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, img, px, AnyElement, App, Div, FontStyle, FontWeight, HighlightStyle, InteractiveText, SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window};
use ropey::Rope;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

pub type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub struct Style {
    pub theme: Theme,
    pub size: f32,
    pub on_link: OnLink,
    /// Folder that relative image paths start from.
    pub base: Option<PathBuf>,
}

pub fn render(blocks: &[Block], s: &Style) -> Vec<AnyElement> {
    let mut id = 0;
    blocks.iter().map(|b| block(b, s, &mut id)).collect()
}

fn block(b: &Block, s: &Style, id: &mut usize) -> AnyElement {
    let t = &s.theme;
    match b {
        Block::Heading(level, r) => {
            let size = s.size * [2.0, 1.5, 1.25, 1.1, 1.0, 0.9][(*level as usize - 1).min(5)];
            div().text_size(px(size)).font_weight(FontWeight::BOLD).text_color(hex(t.syntax.heading)).child(text(r, s, id)).into_any_element()
        }
        Block::Para(r) => text(r, s, id).into_any_element(),
        Block::Code { lang, text } => code(lang, text, s).into_any_element(),
        Block::Rule => div().h(px(1.)).w_full().my_1().bg(hex(t.border)).into_any_element(),
        Block::Quote(inner) => div()
            .pl_3()
            .border_l_4()
            .border_color(hex(t.border))
            .text_color(hex(t.muted))
            .flex()
            .flex_col()
            .gap_2()
            .children(inner.iter().map(|b| block(b, s, id)).collect::<Vec<_>>())
            .into_any_element(),
        Block::List { start, items } => {
            let mut numbers = vec![start.unwrap_or(0)];
            let rows: Vec<Div> = items
                .iter()
                .map(|it| {
                    numbers.truncate(it.depth + 1);
                    if numbers.len() <= it.depth {
                        numbers.resize(it.depth + 1, 1);
                    }
                    let mark = match (it.task, start) {
                        (Some(done), _) => if done { "☑".to_string() } else { "☐".into() },
                        (None, Some(_)) => format!("{}.", numbers[it.depth]),
                        (None, None) => "•".into(),
                    };
                    numbers[it.depth] = numbers[it.depth].saturating_add(1);
                    div().flex().pl(px(8. + 20. * it.depth as f32)).gap_2().child(div().flex_none().min_w(px(14.)).child(mark)).child(div().flex_1().min_w_0().child(text(&it.text, s, id)))
                })
                .collect();
            div().flex().flex_col().gap_1().children(rows).into_any_element()
        }
        Block::Table { head, rows } => {
            let cols = head.len().max(1);
            let mut row = |cells: &[Vec<Run>], bold: bool| {
                div().flex().border_b_1().border_color(hex(t.border)).when(bold, |d| d.font_weight(FontWeight::BOLD).bg(hex(t.sidebar_bg))).children(
                    (0..cols)
                        .map(|k| div().flex_1().min_w_0().px_2().py_1().border_r_1().border_color(hex(t.border)).children(cells.get(k).map(|c| text(c, s, id))))
                        .collect::<Vec<_>>(),
                )
            };
            let first = row(head, true);
            let rest: Vec<Div> = rows.iter().map(|r| row(r, false)).collect();
            div().flex().flex_col().border_t_1().border_l_1().border_color(hex(t.border)).child(first).children(rest).into_any_element()
        }
    }
}

/// Runs as one wrapping text; images stand on their own below it.
fn text(runs: &[Run], s: &Style, id: &mut usize) -> Div {
    let t = &s.theme;
    let mut all = String::new();
    let mut styles: Vec<(Range<usize>, HighlightStyle)> = vec![];
    let mut links: Vec<(Range<usize>, String)> = vec![];
    let mut images: Vec<AnyElement> = vec![];
    for r in runs {
        if let Some(src) = &r.image {
            let file = s.base.as_ref().map(|b| b.join(src)).filter(|p| !src.contains(':') && p.is_file());
            match file {
                Some(p) => images.push(img(p).max_w_full().into_any_element()),
                None => images.push(div().text_color(hex(t.muted)).child(format!("🖼 {}", if r.text.is_empty() { src } else { &r.text })).into_any_element()),
            }
            continue;
        }
        let at = all.len()..all.len() + r.text.len();
        all.push_str(&r.text);
        let color = if r.link.is_some() { Some(t.syntax.link) } else if r.code { Some(t.syntax.string) } else { None };
        let style = HighlightStyle {
            color: color.map(hex),
            font_weight: r.bold.then_some(FontWeight::BOLD),
            font_style: r.italic.then_some(FontStyle::Italic),
            background_color: r.code.then(|| hex(t.line_highlight)),
            underline: r.link.is_some().then(|| UnderlineStyle { thickness: px(1.), ..Default::default() }),
            strikethrough: r.strike.then(|| StrikethroughStyle { thickness: px(1.), ..Default::default() }),
            ..Default::default()
        };
        if style != HighlightStyle::default() {
            styles.push((at.clone(), style));
        }
        if let Some(l) = &r.link {
            links.push((at, l.clone()));
        }
    }
    let mut out = div().flex().flex_col().gap_1();
    if !all.is_empty() {
        let styled = StyledText::new(SharedString::from(all)).with_highlights(styles);
        out = if links.is_empty() {
            out.child(styled)
        } else {
            *id += 1;
            let (ranges, targets): (Vec<_>, Vec<_>) = links.into_iter().unzip();
            let on_link = s.on_link.clone();
            out.child(InteractiveText::new(("md-text", *id), styled).on_click(ranges, move |i, w, cx| on_link(&targets[i], w, cx)))
        };
    }
    out.children(images)
}

fn code(lang: &str, text: &str, s: &Style) -> Div {
    let t = &s.theme;
    let rope = Rope::from_str(text);
    let mut syntax = Syntax::new(Language::from_path(&format!("x.{}", extension(lang))));
    let colours: Vec<(Range<usize>, HighlightStyle)> = syntax
        .as_mut()
        .map(|x| {
            x.parse(&rope);
            x.highlight_bytes(&rope, 0..text.len())
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|(r, _)| r.end <= text.len() && text.is_char_boundary(r.start) && text.is_char_boundary(r.end))
        .map(|(r, k)| (r, HighlightStyle { color: Some(hex(t.syntax.color(k))), ..Default::default() }))
        .collect();
    div()
        .p_2()
        .rounded_sm()
        .overflow_hidden()
        .bg(hex(t.line_highlight))
        .font(mono_font())
        .text_size(px(s.size * 0.93))
        .child(StyledText::new(SharedString::from(text.to_string())).with_highlights(colours))
}

/// File extension for the language name after a code fence.
fn extension(lang: &str) -> &str {
    match lang {
        "rust" => "rs",
        "javascript" => "js",
        "typescript" => "ts",
        "python" => "py",
        "markdown" => "md",
        other => other,
    }
}

/// Open an address in the system browser; anything but a web or mail address is ignored.
pub fn open_web(url: &str, cx: &mut App) {
    let scheme = url.split(':').next().unwrap_or_default().to_ascii_lowercase();
    if matches!(scheme.as_str(), "http" | "https" | "mailto") {
        cx.open_url(url);
    }
}
