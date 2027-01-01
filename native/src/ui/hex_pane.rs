//! The hex view: a file's bytes as they are on disk, sixteen to a row, read piece by piece. Typing overwrites bytes
//! (hex digits on the left, text on the right); nothing is written before Save.
use super::changes_pane::size_text;
use super::diff_pane::bar;
use super::editor_element::{hex, mono_font};
use super::features::action_button;
use super::flow::Flow;
use super::panes;
use super::text_field::{FieldEvent, TextField};
use super::text_input::{field_keys, FieldKey, FocusInput};
use super::workbench::{apply_settings, Workbench};
use crate::document::{disk_sig, parse_read, Document, ReadOutcome};
use crate::editor::Motion;
use crate::services::Services;
use crate::state::EditCmd;
use gpui::prelude::*;
use gpui::{canvas, div, point, px, App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, HighlightStyle, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, ScrollEvent, StyledText, Subscription, UTF16Selection, WeakEntity, Window};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};

const ROW_BYTES: u64 = 16;
const ROW: f32 = 20.0;
/// Space left of the offsets.
const LEFT: f32 = 8.0;
const FONT_SIZE: f32 = 13.0;
/// Bytes are read and kept in blocks of this size.
const BLOCK: u64 = 16 * 1024;
const KEPT_BLOCKS: usize = 512;
const MAX_COPY: u64 = 16 << 20;
/// Columns of a row: the offset, the bytes with a wider gap in the middle, and the text.
const HEX_COL: usize = 10;
const TEXT_COL: usize = HEX_COL + 3 * ROW_BYTES as usize + 2;

fn hex_col(k: usize) -> usize {
    HEX_COL + 3 * k + usize::from(k >= 8)
}

/// The byte in the row under a column, and whether that is in the text part.
fn byte_at(col: f32) -> (u64, bool) {
    if col >= TEXT_COL as f32 - 1.0 {
        return (((col - TEXT_COL as f32).max(0.) as u64).min(ROW_BYTES - 1), true);
    }
    let k = (0..ROW_BYTES as usize).rev().find(|k| col >= hex_col(*k) as f32 - 0.5).unwrap_or(0);
    (k as u64, false)
}

/// `0x1F`, `1F` or `31`. Letters make it hexadecimal, as the web UI reads it.
pub fn parse_offset(s: &str) -> Option<u64> {
    let s = s.trim();
    let digits = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
    match digits {
        Some(d) => u64::from_str_radix(d, 16).ok(),
        None if s.bytes().any(|b| b.is_ascii_alphabetic()) => u64::from_str_radix(s, 16).ok(),
        None => s.parse().ok(),
    }
}

/// Bytes from pasted hex digits such as `DE AD be ef` or `0xDE,0xAD`; `None` when it is something else.
pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    let plain = s.replace("0x", " ").replace("0X", " ");
    let digits: Vec<u32> = plain.chars().filter(|c| !c.is_whitespace() && *c != ',').map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    (!digits.is_empty() && digits.len().is_multiple_of(2)).then(|| digits.chunks(2).map(|p| (p[0] * 16 + p[1]) as u8).collect())
}

pub struct HexPane {
    wb: WeakEntity<Workbench>,
    services: Services,
    pub path: PathBuf,
    size: u64,
    mtime: Option<f64>,
    blocks: HashMap<u64, Vec<u8>>,
    loading: Vec<u64>,
    /// Goes up when the file is read again; answers to older requests are dropped.
    generation: u64,
    pub edits: BTreeMap<u64, u8>,
    /// What the changed bytes were before each step: an edited byte, or the one on disk.
    undo: Vec<Vec<(u64, Option<u8>)>>,
    redo: Vec<Vec<(u64, Option<u8>)>>,
    pub cursor: u64,
    anchor: u64,
    /// The next digit goes to the low half of the byte.
    low: bool,
    /// The last byte was typed: there is no place for the next one.
    full: bool,
    /// Typing goes to the text side.
    text_side: bool,
    top: u64,
    rows: u64,
    body: Bounds<Pixels>,
    char_width: Pixels,
    pub error: Option<String>,
    offset_field: Entity<TextField>,
    focus_handle: FocusHandle,
    _events: Subscription,
}

impl HexPane {
    pub fn new(wb: WeakEntity<Workbench>, services: Services, path: PathBuf, cx: &mut Context<Self>) -> Self {
        let theme = panes::theme(cx);
        let offset_field = cx.new(|cx| {
            let mut f = TextField::new(None, theme, cx);
            f.placeholder = "Go to offset (hex 0x… or decimal)".into();
            f.cols = 32;
            f
        });
        let events = cx.subscribe(&offset_field, |v: &mut Self, f, e: &FieldEvent, cx| {
            if let (FieldEvent::Submit, Some(at)) = (e, parse_offset(&f.read(cx).text())) {
                v.go_to(at, false, cx);
            }
        });
        let mut me = Self {
            wb, services, path, size: 0, mtime: None, blocks: HashMap::new(), loading: vec![], generation: 0, edits: BTreeMap::new(), undo: vec![], redo: vec![], cursor: 0, anchor: 0, low: false, full: false, text_side: false, top: 0, rows: 30,
            body: Bounds::default(), char_width: px(8.), error: None, offset_field, focus_handle: cx.focus_handle(), _events: events,
        };
        me.reload(cx);
        me
    }

    /// Read the file again; changes that were not saved are gone.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.blocks.clear();
        self.loading.clear();
        self.edits.clear();
        self.undo.clear();
        self.redo.clear();
        let (svc, generation, path) = (self.services.clone(), self.generation, json!(self.path.to_string_lossy()));
        cx.spawn(async move |this, cx| {
            let st = svc.call("fs:stat", vec![path]).await;
            let _ = this.update(cx, |v, cx| {
                if v.generation != generation {
                    return;
                }
                match st {
                    Ok(s) if s["exists"] == true && s["isDir"] != true => {
                        v.error = None;
                        v.size = s["size"].as_u64().unwrap_or(0);
                        v.mtime = s["mtime"].as_f64();
                        v.go_to(v.cursor, false, cx);
                    }
                    Ok(_) => v.error = Some("the file does not exist".into()),
                    Err(e) => v.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn byte(&self, at: u64) -> Option<u8> {
        self.edits.get(&at).copied().or_else(|| self.blocks.get(&(at / BLOCK))?.get((at % BLOCK) as usize).copied())
    }

    fn total_rows(&self) -> u64 {
        self.size.div_ceil(ROW_BYTES).max(1)
    }

    fn last_top(&self) -> u64 {
        self.total_rows().saturating_sub(self.rows)
    }

    fn scroll_to(&mut self, row: u64, cx: &mut Context<Self>) {
        self.top = row.min(self.last_top());
        self.fetch(cx);
        cx.notify();
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.size == 0 {
            return;
        }
        let (from, to) = (self.top * ROW_BYTES, ((self.top + self.rows + 1) * ROW_BYTES).min(self.size));
        if self.blocks.len() > KEPT_BLOCKS {
            self.blocks.clear();
        }
        for block in from / BLOCK..=(to.max(1) - 1) / BLOCK {
            if self.blocks.contains_key(&block) || self.loading.contains(&block) {
                continue;
            }
            self.loading.push(block);
            let (svc, generation, path) = (self.services.clone(), self.generation, json!(self.path.to_string_lossy()));
            cx.spawn(async move |this, cx| {
                let bytes = read_bytes(&svc, path, block * BLOCK, BLOCK).await;
                let _ = this.update(cx, |v, cx| {
                    if v.generation != generation {
                        return;
                    }
                    v.loading.retain(|b| *b != block);
                    match bytes {
                        Ok(b) => {
                            v.blocks.insert(block, b);
                        }
                        Err(e) => v.error = Some(e),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Put the cursor on a byte and make it visible.
    pub fn go_to(&mut self, at: u64, extend: bool, cx: &mut Context<Self>) {
        self.cursor = at.min(self.size.saturating_sub(1));
        self.low = false;
        self.full = false;
        if !extend {
            self.anchor = self.cursor;
        }
        let row = self.cursor / ROW_BYTES;
        let top = if row < self.top {
            row
        } else if row >= self.top + self.rows {
            row + 1 - self.rows
        } else {
            self.top
        };
        self.scroll_to(top, cx);
    }

    fn selection(&self) -> Range<u64> {
        self.cursor.min(self.anchor)..(self.cursor.max(self.anchor) + 1).min(self.size)
    }

    // ---- editing

    fn set(&mut self, bytes: &[(u64, u8)]) {
        let mut before = vec![];
        for (at, b) in bytes.iter().filter(|(at, _)| *at < self.size) {
            before.push((*at, self.edits.insert(*at, *b)));
        }
        if !before.is_empty() {
            self.undo.push(before);
            self.redo.clear();
        }
    }

    fn step(&mut self, back: bool, cx: &mut Context<Self>) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(step) = from.pop() else { return };
        let edits = &mut self.edits;
        let mut other: Vec<_> = step
            .iter()
            .rev()
            .map(|(at, old)| match old {
                Some(b) => (*at, edits.insert(*at, *b)),
                None => (*at, edits.remove(at)),
            })
            .collect();
        other.reverse();
        to.push(other);
        if let Some((at, _)) = step.first() {
            self.go_to(*at, false, cx);
        }
    }

    fn advance(&mut self, by: u64, cx: &mut Context<Self>) {
        let to = self.cursor + by;
        self.go_to(to, false, cx);
        self.full = to >= self.size;
    }

    pub fn type_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let start = self.selection().start;
        if self.cursor != self.anchor {
            self.go_to(start, false, cx);
        }
        if self.full {
            return self.tell("This is the end of the file; the hex view does not change a file's size.", false, cx);
        }
        if self.text_side {
            let bytes: Vec<(u64, u8)> = text.bytes().enumerate().map(|(i, b)| (self.cursor + i as u64, b)).collect();
            self.set(&bytes);
            return self.advance(bytes.len() as u64, cx);
        }
        for d in text.chars().filter_map(|c| c.to_digit(16)) {
            // a byte that is still being read cannot keep its other half
            let Some(old) = self.byte(self.cursor) else { return };
            let new = if self.low { (old & 0xf0) | d as u8 } else { (old & 0x0f) | ((d as u8) << 4) };
            self.set(&[(self.cursor, new)]);
            if self.low {
                self.advance(1, cx);
                if self.full {
                    break;
                }
            } else {
                self.low = true;
            }
        }
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else { return };
        let bytes = if self.text_side { Some(text.into_bytes()) } else { parse_hex(&text) };
        let Some(bytes) = bytes else { return self.tell("The clipboard holds no hexadecimal bytes. Click the text column to paste text.", true, cx) };
        let start = self.selection().start;
        let list: Vec<(u64, u8)> = bytes.iter().enumerate().map(|(i, b)| (start + i as u64, *b)).collect();
        let cut = list.len() as u64 > self.size.saturating_sub(start);
        self.set(&list);
        self.go_to(start + list.len() as u64, false, cx);
        if cut {
            self.tell("The clipboard was longer than the rest of the file; the hex view does not change a file's size.", false, cx);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let range = self.selection();
        if range.is_empty() {
            return;
        }
        if range.end - range.start > MAX_COPY {
            return self.tell("The selection is too large to copy", true, cx);
        }
        let (svc, path, as_text) = (self.services.clone(), json!(self.path.to_string_lossy()), self.text_side);
        cx.spawn(async move |this, cx| {
            let bytes = read_bytes(&svc, path, range.start, range.end - range.start).await;
            let _ = this.update(cx, |v, cx| {
                let mut bytes = match bytes {
                    Ok(b) => b,
                    Err(e) => return v.tell(&e, true, cx),
                };
                for (at, b) in v.edits.range(range.clone()) {
                    if let Some(x) = bytes.get_mut((at - range.start) as usize) {
                        *x = *b;
                    }
                }
                let text = if as_text { String::from_utf8_lossy(&bytes).into_owned() } else { bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ") };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            });
        })
        .detach();
    }

    fn tell(&self, text: &str, error: bool, cx: &mut Context<Self>) {
        let (wb, text) = (self.wb.clone(), text.to_string());
        cx.defer(move |cx| {
            let _ = wb.update(cx, |w, cx| {
                w.state.set_status(text, error);
                cx.notify();
            });
        });
    }

    fn with_workbench(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) + 'static) {
        let wb = self.wb.clone();
        cx.defer(move |cx| {
            let _ = wb.update(cx, f);
        });
    }

    fn key(&mut self, key: FieldKey, _: &mut Window, cx: &mut Context<Self>) {
        let cmd = match key {
            FieldKey::Copy | FieldKey::Cut => return self.copy(cx),
            FieldKey::Paste => return self.paste(cx),
            FieldKey::Edit(c) => c,
        };
        let (at, page) = (self.cursor, self.rows.saturating_sub(1).max(1) * ROW_BYTES);
        match cmd {
            EditCmd::Move(m, extend) => {
                let to = match m {
                    // a half-typed byte is left first
                    Motion::Left if self.low => at,
                    Motion::Left | Motion::WordLeft => at.saturating_sub(1),
                    Motion::Right | Motion::WordRight => at + 1,
                    Motion::Up => at.checked_sub(ROW_BYTES).unwrap_or(at),
                    Motion::Down => if at + ROW_BYTES < self.size { at + ROW_BYTES } else { at },
                    Motion::PageUp(_) => at.checked_sub(page).unwrap_or(at % ROW_BYTES),
                    Motion::PageDown(_) => at + page,
                    Motion::LineStart => at - at % ROW_BYTES,
                    Motion::LineEnd => at - at % ROW_BYTES + ROW_BYTES - 1,
                    Motion::DocStart => 0,
                    Motion::DocEnd => self.size,
                };
                self.go_to(to, extend, cx);
            }
            EditCmd::Backspace => self.go_to(if self.low { at } else { at.saturating_sub(1) }, false, cx),
            EditCmd::Tab | EditCmd::Outdent => {
                self.text_side = !self.text_side;
                self.low = false;
                cx.notify();
            }
            EditCmd::Undo => self.step(true, cx),
            EditCmd::Redo => self.step(false, cx),
            EditCmd::SelectAll => {
                self.anchor = 0;
                self.cursor = self.size.saturating_sub(1);
                cx.notify();
            }
            EditCmd::Escape => self.go_to(at, false, cx),
            _ => {}
        }
    }

    fn mouse(&mut self, at: gpui::Point<Pixels>, extend: bool, cx: &mut Context<Self>) {
        let row = ((at.y - self.body.top()) / px(ROW)).max(0.) as u64;
        let (k, text_side) = byte_at((at.x - self.body.left() - px(LEFT)) / self.char_width);
        self.text_side = text_side;
        self.go_to((self.top + row) * ROW_BYTES + k, extend, cx);
    }

    pub fn focus_offset(&mut self, cx: &mut Context<Self>) {
        self.offset_field.update(cx, |f, cx| f.focus_soon(cx));
    }

    /// One row as text with the colours of its changed, selected and current bytes.
    fn row(&self, row: u64, t: &crate::theme::Theme) -> StyledText {
        let start = row * ROW_BYTES;
        let mut text = format!("{start:08X}  ");
        let mut styles: Vec<(Range<usize>, HighlightStyle)> = vec![(0..text.len(), HighlightStyle { color: Some(hex(t.gutter_fg)), ..Default::default() })];
        let sel = self.selection();
        let mut ascii: Vec<(char, Option<HighlightStyle>)> = vec![];
        for k in 0..ROW_BYTES {
            if k == 8 {
                text.push(' ');
            }
            let at = start + k;
            if at >= self.size {
                text.push_str("   ");
                continue;
            }
            let b = self.byte(at);
            let changed = self.edits.contains_key(&at).then(|| hex(t.syntax.keyword));
            let marked = |mine: bool| {
                let bg = sel.contains(&at).then(|| hex(if mine { t.selection } else { t.hover }));
                (changed.is_some() || bg.is_some()).then(|| HighlightStyle { color: changed, background_color: bg, ..Default::default() })
            };
            let from = text.len();
            text.push_str(&b.map_or("..".into(), |b| format!("{b:02X}")));
            if let Some(s) = marked(!self.text_side) {
                styles.push((from..text.len(), s));
            }
            text.push(' ');
            ascii.push((b.map_or(' ', |b| if (32..127).contains(&b) { b as char } else { '·' }), marked(self.text_side)));
        }
        text.push(' ');
        for (c, style) in ascii {
            let from = text.len();
            text.push(c);
            if let Some(s) = style {
                styles.push((from..text.len(), s));
            }
        }
        StyledText::new(text).with_highlights(styles)
    }
}

async fn read_bytes(svc: &Services, path: Value, from: u64, len: u64) -> Result<Vec<u8>, String> {
    let v = svc.call("fs:readBytes", vec![path, json!(from), json!(len)]).await?;
    tm_core::bytes::decode(&v).ok_or_else(|| "The file service gave no bytes".into())
}

impl Focusable for HexPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl gpui::EntityInputHandler for HexPane {
    fn text_for_range(&mut self, _: Range<usize>, _: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.type_text(text, cx);
    }
    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, _: &str, _: Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) {}
    fn bounds_for_range(&mut self, _: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let row = (self.cursor / ROW_BYTES).saturating_sub(self.top) as f32;
        let k = (self.cursor % ROW_BYTES) as usize;
        let col = if self.text_side { TEXT_COL + k } else { hex_col(k) };
        Some(Bounds::new(self.body.origin + point(self.char_width * col as f32, px(ROW * row)), gpui::size(self.char_width, px(ROW))))
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

impl Render for HexPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = panes::theme(cx);
        self.offset_field.update(cx, |f, _| f.theme = t);
        let changed = match self.edits.len() {
            0 => String::new(),
            n => format!(" · {n} byte(s) changed"),
        };
        let head = bar(&t)
            .child("Hex View")
            .child(div().px_2().text_color(hex(t.muted)).child(format!("{} · {}{changed}", name_of(&self.path), size_text(self.size))))
            .child(div().w(px(290.)).child(self.offset_field.clone()))
            .child(div().flex_1())
            .child(div().px_2().text_color(hex(t.muted)).child(format!("0x{:X}", self.cursor)))
            .when(!self.edits.is_empty(), |d| d.child(action_button("hex-save", "Save", true, &t).on_click(cx.listener(|v, _, _, cx| v.with_workbench(cx, |w, cx| w.hex_save(cx))))))
            .child(action_button("hex-reload", "Reload", false, &t).on_click(cx.listener(|v, _, _, cx| v.with_workbench(cx, |w, cx| w.hex_reload(cx)))))
            .child(action_button("hex-as-text", "Open as Text", false, &t).on_click(cx.listener(|v, _, _, cx| v.with_workbench(cx, |w, cx| w.hex_as_text(cx)))));
        let root = div().id("hex-view").track_focus(&self.focus_handle).flex_1().min_h_0().flex().flex_col().text_size(px(FONT_SIZE));
        if let Some(e) = &self.error {
            return root.child(head).child(div().p_3().text_color(hex(t.error)).child(format!("Cannot open: {e}")));
        }
        let end = (self.top + self.rows + 1).min(self.total_rows());
        let rows: Vec<_> = (self.top..end).map(|r| div().h(px(ROW)).pl(px(LEFT)).flex().items_center().whitespace_nowrap().when(r == self.cursor / ROW_BYTES, |d| d.bg(hex(t.line_highlight))).child(self.row(r, &t))).collect();
        let me = cx.entity().downgrade();
        let measure = canvas(
            move |bounds, window, cx| {
                let ts = window.text_system();
                let width = ts.advance(ts.resolve_font(&mono_font()), px(FONT_SIZE), '0').map_or(px(8.), |s| s.width);
                let rows = ((bounds.size.height / px(ROW)).floor() as u64).max(1);
                let _ = me.update(cx, |v, cx| {
                    v.body = bounds;
                    v.char_width = width;
                    if v.rows != rows {
                        v.rows = rows;
                        v.scroll_to(v.top, cx);
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let body = div()
            .id("hex-rows")
            .debug_selector(|| "hex-rows".into())
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .font(mono_font())
            .on_scroll(cx.listener(|v, e: &ScrollEvent, _, cx| {
                let rows = -(e.delta.pixel_delta(px(ROW)).y / px(ROW));
                let step = if rows.abs() < 1. { rows.signum() } else { rows.round() } as i64;
                v.scroll_to(v.top.saturating_add_signed(step), cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|v, e: &MouseDownEvent, w, cx| {
                w.focus(&v.focus_handle, cx);
                v.mouse(e.position, e.modifiers.shift, cx);
            }))
            .on_mouse_move(cx.listener(|v, e: &MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(MouseButton::Left) {
                    v.mouse(e.position, true, cx);
                }
            }))
            .child(measure)
            .child(FocusInput { view: cx.entity(), focus: self.focus_handle.clone() })
            .children(rows);
        let part = self.top as f32 / self.last_top().max(1) as f32;
        let slider = div().w(px(12.)).flex_none().h_full().relative().bg(hex(t.sidebar_bg)).child(div().absolute().left(px(2.)).w(px(8.)).h(px(28.)).rounded_sm().bg(hex(t.muted)).top(gpui::relative(part * 0.94)));
        field_keys(root, cx, Self::key)
            .on_action(cx.listener(|v, _: &super::actions::Save, _, cx| v.with_workbench(cx, |w, cx| w.hex_save(cx))))
            .child(head)
            .child(div().flex_1().min_h_0().flex().child(body).child(slider))
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map_or_else(|| p.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

impl Workbench {
    /// Between the bytes and the text of the same file.
    pub fn toggle_hex(&mut self, cx: &mut Context<Self>) {
        if self.front::<HexPane>().is_some() {
            return self.hex_as_text(cx);
        }
        let Some(d) = self.state.doc().filter(|_| self.pane_in_front().is_none()) else { return self.report("Hex view needs a file on disk.", true, cx) };
        let Some(path) = d.doc.path.clone() else { return self.report("Hex view needs a file on disk.", true, cx) };
        if d.doc.is_dirty() {
            self.report("Hex view shows the file as saved on disk.", false, cx);
        }
        self.open_hex(path, cx);
    }

    pub fn open_hex(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some((id, _)) = self.panes_of::<HexPane>().into_iter().find(|(_, v)| v.read(cx).path == path) {
            return self.show_pane(id, cx);
        }
        let (wb, svc, title) = (cx.entity().downgrade(), self.services.clone(), format!("{} [hex]", name_of(&path)));
        let view = cx.new(|cx| HexPane::new(wb, svc, path, cx));
        self.open_pane(title, view, cx);
    }

    /// The file on disk changed: a hex view of it without changes of its own shows the new bytes.
    pub(super) fn hex_changed_on_disk(&mut self, path: &Path, cx: &mut Context<Self>) {
        for (_, v) in self.panes_of::<HexPane>() {
            v.update(cx, |v, cx| if v.path == path && v.edits.is_empty() { v.reload(cx) });
        }
    }

    pub fn hex_reload(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.front::<HexPane>() else { return };
        self.flow(cx, move |f| async move {
            f.may_lose(&view, "Reload").await.then_some(())?;
            f.update(|_, cx| view.update(cx, |v, cx| v.reload(cx)))
        });
    }

    pub fn hex_as_text(&mut self, cx: &mut Context<Self>) {
        let (Some(view), Some(id)) = (self.front::<HexPane>(), self.pane_in_front().map(|p| p.id)) else { return };
        let path = view.read(cx).path.clone();
        self.flow(cx, move |f| async move {
            f.may_lose(&view, "Open as Text").await.then_some(())?;
            if f.update(|w, _| w.state.find_open_path(&path).is_some())? {
                return f.update(|w, cx| {
                    w.drop_pane(id, cx);
                    w.open_path(path, cx);
                });
            }
            match f.forced_text(path).await {
                Ok(mut doc) => f.update(|w, cx| {
                    apply_settings(&w.services, &mut doc);
                    w.drop_pane(id, cx);
                    w.state.add(doc);
                    w.watch_open_files();
                }),
                Err(e) => {
                    f.fail(e);
                    None
                }
            }
        });
    }

    pub fn hex_save(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.front::<HexPane>() else { return };
        self.flow(cx, move |f| async move {
            f.save_hex(&view).await;
            Some(())
        });
    }
}

impl Flow {
    async fn may_lose(&self, view: &Entity<HexPane>, button: &str) -> bool {
        let Some((n, name)) = self.update(|_, cx| view.read_with(cx, |v, _| (v.edits.len(), name_of(&v.path)))) else { return false };
        n == 0 || self.confirm(format!("Discard the changes to {name}?"), button, format!("{n} changed byte(s) are not saved.")).await
    }

    async fn save_hex(&self, view: &Entity<HexPane>) -> Option<()> {
        let (path, edits, mtime, size) = self.update(|_, cx| view.read_with(cx, |v, _| (v.path.clone(), v.edits.clone(), v.mtime, v.size)))?;
        let (name, list) = (name_of(&path), json!(edits.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>()));
        if edits.is_empty() {
            return None;
        }
        let mut clear = false;
        loop {
            let r = match self.call("fs:patchBytes", vec![json!(path.to_string_lossy()), list.clone(), json!({ "mtime": mtime, "size": size, "clearReadonly": clear })]).await {
                Ok(v) => v,
                Err(e) => {
                    self.fail(format!("{name} was not saved: {e}"));
                    return None;
                }
            };
            if r["ok"] == true {
                self.update(|_, cx| {
                    view.update(cx, |v, _| {
                        v.mtime = r["mtime"].as_f64();
                        for (at, b) in edits {
                            if let Some(x) = v.blocks.get_mut(&(at / BLOCK)).and_then(|l| l.get_mut((at % BLOCK) as usize)) {
                                *x = b;
                            }
                            // typed over again while the file was being written
                            if v.edits.get(&at) == Some(&b) {
                                v.edits.remove(&at);
                            }
                        }
                        v.undo.clear();
                        v.redo.clear();
                    })
                })?;
                self.note(format!("Saved {name}"));
                // the text of the same file is now an older one
                return self.update(|w, cx| w.changed_on_disk(path, true, cx));
            }
            match r["error"].as_str() {
                Some("readonly") if !clear => {
                    self.confirm(format!("{name} is read-only."), "Overwrite", "Overwriting makes the file writable first.").await.then_some(())?;
                    clear = true;
                }
                Some("changed") => {
                    self.fail(format!("{name} changed on disk since it was read. Nothing was saved; use Reload to see its bytes now."));
                    return None;
                }
                _ => {
                    self.fail(format!("{name} was not saved: {}", r["message"].as_str().unwrap_or("the file is still read-only")));
                    return None;
                }
            }
        }
    }

    /// The text of a file, whatever is in it.
    async fn forced_text(&self, path: PathBuf) -> Result<Document, String> {
        let answer = self.call("fs:read", vec![json!(path.to_string_lossy()), json!({ "force": true })]).await?;
        let (encoding, bom, eol) = match parse_read(&answer)? {
            ReadOutcome::Text { encoding, bom, eol, .. } | ReadOutcome::Chunked { encoding, bom, eol, .. } => (encoding, bom, eol),
            _ => return Err(format!("{} cannot be shown as text", path.display())),
        };
        let read_only = answer["readonly"] == true;
        let (lossless, disk) = (answer["lossless"].as_bool().unwrap_or(false), disk_sig(&answer));
        let mut doc = Document::open(path, &self.whole_text(answer).await?, encoding, bom, eol);
        doc.lossless = lossless;
        doc.lock_for(read_only);
        doc.disk = disk;
        Ok(doc)
    }
}

#[cfg(all(test, feature = "test-support"))]
#[path = "hex_tests.rs"]
mod tests;
