//! Text entry for views that own their focus (the terminal, the commit box, the Source Control prompts). The
//! workbench's single input sink only serves its own fields, so these views register their own input handler, and
//! they answer the workbench's editing actions themselves before the actions bubble up to the editor.
use super::actions;
use super::editor_element::hex;
use crate::editor::{EditorModel, Motion};
use crate::state::EditCmd;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, App, Bounds, Context, Div, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, GlobalElementId, InspectorElementId, LayoutId, Pixels, Stateful, Style, Window};
use std::ops::Range;

/// Registers `view` as the window's text input handler while `focus` has the keyboard.
pub struct FocusInput<V: 'static> {
    pub view: Entity<V>,
    pub focus: FocusHandle,
}

impl<V: EntityInputHandler> gpui::Element for FocusInput<V> {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let style = Style { position: gpui::Position::Absolute, ..Style::default() };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.handle_input(&self.focus, ElementInputHandler::new(bounds, self.view.clone()), cx);
    }
}

/// A keyboard command for a text field, from the workbench's actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKey {
    Edit(EditCmd),
    Copy,
    Cut,
    Paste,
}

/// Handle the workbench's editing actions on `el` (the focused field's element). Handlers stop propagation, so the
/// editor underneath does not also receive them.
pub fn field_keys<V: 'static>(el: Stateful<Div>, cx: &mut Context<V>, f: fn(&mut V, FieldKey, &mut Window, &mut Context<V>)) -> Stateful<Div> {
    use actions::*;
    macro_rules! on {
        ($el:expr, $($action:ident => $key:expr),* $(,)?) => {
            $el $( .on_action(cx.listener(move |v: &mut V, _: &$action, w: &mut Window, cx: &mut Context<V>| f(v, $key, w, cx))) )*
        };
    }
    let mv = |m: Motion, ext: bool| FieldKey::Edit(EditCmd::Move(m, ext));
    on!(el,
        MoveLeft => mv(Motion::Left, false), MoveRight => mv(Motion::Right, false), MoveUp => mv(Motion::Up, false), MoveDown => mv(Motion::Down, false),
        SelectLeft => mv(Motion::Left, true), SelectRight => mv(Motion::Right, true), SelectUp => mv(Motion::Up, true), SelectDown => mv(Motion::Down, true),
        MoveWordLeft => mv(Motion::WordLeft, false), MoveWordRight => mv(Motion::WordRight, false),
        SelectWordLeft => mv(Motion::WordLeft, true), SelectWordRight => mv(Motion::WordRight, true),
        MoveLineStart => mv(Motion::LineStart, false), MoveLineEnd => mv(Motion::LineEnd, false),
        SelectLineStart => mv(Motion::LineStart, true), SelectLineEnd => mv(Motion::LineEnd, true),
        MoveDocStart => mv(Motion::DocStart, false), MoveDocEnd => mv(Motion::DocEnd, false),
        SelectDocStart => mv(Motion::DocStart, true), SelectDocEnd => mv(Motion::DocEnd, true),
        PageUp => mv(Motion::PageUp(0), false), PageDown => mv(Motion::PageDown(0), false),
        Backspace => FieldKey::Edit(EditCmd::Backspace), Delete => FieldKey::Edit(EditCmd::Delete),
        DeleteWordLeft => FieldKey::Edit(EditCmd::DeleteWordLeft), DeleteWordRight => FieldKey::Edit(EditCmd::DeleteWordRight),
        Enter => FieldKey::Edit(EditCmd::Enter), ShiftEnter => FieldKey::Edit(EditCmd::ShiftEnter),
        Tab => FieldKey::Edit(EditCmd::Tab), Outdent => FieldKey::Edit(EditCmd::Outdent), Escape => FieldKey::Edit(EditCmd::Escape),
        Undo => FieldKey::Edit(EditCmd::Undo), Redo => FieldKey::Edit(EditCmd::Redo), SelectAll => FieldKey::Edit(EditCmd::SelectAll),
        Copy => FieldKey::Copy, Cut => FieldKey::Cut, Paste => FieldKey::Paste,
    )
}

/// Whether a text field keeps a keystroke. Plain typing and editing shortcuts stay; any other shortcut (command
/// palette, Go to File, F-keys …) belongs to the workbench, which then needs the keyboard for its own fields.
pub fn field_keeps(ks: &gpui::Keystroke, mac: bool) -> bool {
    const EDITING: [&str; 15] = ["z", "y", "c", "x", "v", "a", "left", "right", "up", "down", "home", "end", "backspace", "delete", "enter"];
    let m = ks.modifiers;
    let primary = if mac { m.platform } else { m.control };
    let other = if mac { m.control } else { m.platform };
    let function_key = ks.key.len() > 1 && ks.key.starts_with('f') && ks.key[1..].chars().all(|c| c.is_ascii_digit());
    match (primary, m.alt, other) {
        (false, false, false) => !function_key,
        (true, false, false) => EDITING.contains(&ks.key.as_str()),
        (false, true, false) => ["left", "right", "backspace", "delete"].contains(&ks.key.as_str()),
        _ => false,
    }
}

/// Clipboard and editing for a field model; Enter, Escape and Tab are the caller's to interpret first.
pub fn apply_field_key(m: &mut EditorModel, key: FieldKey, multiline: bool, cx: &mut App) {
    match key {
        FieldKey::Edit(cmd) => crate::scm::model::edit_text(m, cmd, multiline),
        FieldKey::Copy => {
            let t = m.copy_text();
            if !t.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
            }
        }
        FieldKey::Cut => {
            let t = m.cut();
            if !t.is_empty() {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(t));
            }
        }
        FieldKey::Paste => {
            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let t = if multiline { t } else { t.replace(['\r', '\n'], " ") };
                m.paste(&t);
            }
        }
    }
}

/// UTF-16 offsets (what the platform input API speaks) to and from character offsets in a field model.
pub fn utf16_to_chars(m: &EditorModel, r: Range<usize>) -> Range<usize> {
    let rope = m.rope();
    let c = |x: usize| rope.utf16_cu_to_char(x.min(rope.len_utf16_cu()));
    c(r.start)..c(r.end)
}

pub fn chars_to_utf16(m: &EditorModel, r: Range<usize>) -> Range<usize> {
    let rope = m.rope();
    let c = |x: usize| rope.char_to_utf16_cu(x.min(rope.len_chars()));
    c(r.start)..c(r.end)
}

/// Replace a range (or the selection) with typed text, the way the workbench's fields do.
pub fn replace_in_field(m: &mut EditorModel, range_utf16: Option<Range<usize>>, text: &str, multiline: bool) {
    if let Some(r) = range_utf16 {
        let r = utf16_to_chars(m, r);
        m.set_selections(vec![crate::editor::Selection::new(r.start, r.end)], 0);
    }
    let text = if multiline { text.to_string() } else { text.replace(['\r', '\n'], "") };
    m.type_text(&text);
}

/// A multi-line text box: one row per line, the caret drawn in the primary selection's line, the selection shaded.
/// `shown` replaces the text for display (dots for a password) and must have the same number of characters.
pub fn text_box(m: &EditorModel, shown: Option<&str>, focused: bool, placeholder: &str, t: &Theme) -> Div {
    let text: Vec<char> = shown.map_or_else(|| m.text(), str::to_string).chars().collect();
    let sel = m.primary();
    let (a, b) = (sel.start().min(text.len()), sel.end().min(text.len()));
    let caret = sel.head.min(text.len());
    let mut lines = vec![];
    let mut start = 0;
    for (i, c) in text.iter().chain(std::iter::once(&'\n')).enumerate() {
        if *c == '\n' {
            lines.push(start..i);
            start = i + 1;
        }
    }
    let part = |r: Range<usize>| text[r].iter().collect::<String>();
    let mut el = div().px_2().py_1().flex().flex_col().bg(hex(t.input_bg)).border_1().border_color(if focused { hex(t.accent) } else { hex(t.border) }).rounded_sm().text_color(hex(t.fg)).text_size(px(13.));
    if text.is_empty() {
        let row = div().h(px(18.)).flex().items_center().whitespace_nowrap().overflow_hidden();
        let row = if focused { row.child(div().w(px(1.5)).h(px(15.)).flex_none().bg(hex(t.cursor))) } else { row };
        return el.child(row.child(div().pl_1().min_w_0().truncate().text_color(hex(t.muted)).child(placeholder.to_string())));
    }
    for line in lines {
        let mut row = div().h(px(18.)).flex().items_center().whitespace_nowrap().overflow_hidden();
        let (s, e) = (line.start, line.end);
        let (sa, sb) = (a.clamp(s, e), b.clamp(s, e));
        row = row.child(part(s..sa));
        if sa < sb {
            row = row.child(div().bg(hex(t.selection)).child(part(sa..sb)));
        }
        let caret_here = focused && a == b && (s..=e).contains(&caret);
        if caret_here {
            row = row.child(part(sb..caret.max(sb))).child(div().w(px(1.5)).h(px(15.)).bg(hex(t.cursor))).child(part(caret.max(sb)..e));
        } else {
            row = row.child(part(sb..e));
        }
        el = el.child(row);
    }
    el
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(s: &'static str) -> gpui::Keystroke {
        gpui::Keystroke::parse(s).unwrap()
    }

    #[test]
    fn fields_keep_typing_and_editing_keys_only() {
        for k in ["a", "shift-a", "enter", "backspace", "left", "ctrl-z", "ctrl-shift-z", "ctrl-v", "ctrl-left", "ctrl-shift-end", "ctrl-enter", "alt-left", "f"] {
            assert!(field_keeps(&ks(k), false), "{k}");
        }
        for k in ["ctrl-shift-p", "ctrl-p", "f1", "f12", "ctrl-`", "alt-c", "ctrl-alt-left", "cmd-z"] {
            assert!(!field_keeps(&ks(k), false), "{k}");
        }
        assert!(field_keeps(&ks("cmd-z"), true));
        assert!(!field_keeps(&ks("cmd-shift-p"), true));
        assert!(!field_keeps(&ks("ctrl-a"), true));
    }

    #[test]
    fn utf16_offsets_and_replacement() {
        let mut m = EditorModel::new("a😀b");
        assert_eq!(utf16_to_chars(&m, 1..3), 1..2);
        assert_eq!(chars_to_utf16(&m, 2..3), 3..4);
        assert_eq!(utf16_to_chars(&m, 9..99), 3..3);
        replace_in_field(&mut m, Some(1..3), "x\ny", false);
        assert_eq!(m.text(), "axyb");
        replace_in_field(&mut m, None, "\n", true);
        assert_eq!(m.text(), "axy\nb");
    }
}
