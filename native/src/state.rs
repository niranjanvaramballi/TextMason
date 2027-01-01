//! The workbench view-model: open documents, which field has the keyboard, the find bar and the command palette.
//! GPUI views render it and forward input to it; everything here is plain Rust and unit-tested.
use crate::document::Document;
use crate::editor::{EditorModel, FindOptions, Motion};
use crate::theme::Theme;
use crate::workspace::{self, Explorer};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Editor,
    Palette,
    Find,
    Replace,
    // ---- Find in Files, Go to File, Run and Debug fields (keys routed in crate::fields)
    Search(crate::search::SearchField),
    QuickOpen,
    Debug(crate::debug::DebugField),
    // ---- the file tree (ui::explorer_view) and the question box (crate::prompt)
    Explorer,
    Prompt,
}

/// Keyboard commands that act on whichever text field has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditCmd {
    Move(Motion, bool),
    Backspace,
    Delete,
    DeleteWordLeft,
    DeleteWordRight,
    Enter,
    ShiftEnter,
    Tab,
    Outdent,
    Undo,
    Redo,
    SelectAll,
    SelectNextOccurrence,
    SelectAllOccurrences,
    AddCaretAbove,
    AddCaretBelow,
    DeleteLine,
    Escape,
    // ---- line commands; `true` is down
    MoveLines(bool),
    CopyLines(bool),
    ToggleComment,
    GoToBracket,
}

pub struct OpenDoc {
    /// Stable across tab moves and closes, so async work (saving, loading) finds its document again.
    pub id: u64,
    pub doc: Document,
    /// First visible line (fractional while scrolling smoothly) and first visible screen column.
    pub scroll_top: f32,
    pub scroll_left: f32,
}

#[derive(Default)]
pub struct FindState {
    pub open: bool,
    pub replace: bool,
    pub query: EditorModel,
    pub replacement: EditorModel,
    pub opts: FindOptions,
    pub matches: Vec<Range<usize>>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct PaletteState {
    pub open: bool,
    pub query: EditorModel,
    pub selected: usize,
    pub items: Vec<usize>,
}

/// What the view has to do after a key press that the state cannot finish alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// Run the palette command with this index into the command table.
    RunCommand(usize),
    /// Enter in a Find in Files, Go to File or Run and Debug field (handled by the view; see crate::fields).
    Act(crate::fields::Act),
    /// A key in the file tree that needs the file service.
    Explorer(workspace::ExplorerAct),
    /// Enter in the question box.
    Prompt,
}

pub struct State {
    pub docs: Vec<OpenDoc>,
    pub active: Option<usize>,
    pub explorer: Explorer,
    pub focus: Focus,
    pub find: FindState,
    pub palette: PaletteState,
    pub theme: Theme,
    /// Editor text size in pixels (`editor.fontSize`).
    pub font_size: f32,
    pub sidebar: bool,
    pub status: Option<(String, bool)>,
    /// Lines that fit in the editor viewport (set by the view after layout); used for paging and auto-scroll.
    pub viewport_lines: usize,
    pub viewport_cols: usize,
    // ---- side bar views, Find in Files, Go to File, Run and Debug
    pub side_view: SideView,
    pub search: crate::search::SearchState,
    pub quick_open: crate::quick_open::QuickOpen,
    pub debug: crate::debug::DebugState,
    // ---- question box (crate::prompt)
    pub prompt: Option<crate::prompt::PromptState>,
    // ---- files whose breakpoints moved with the text and are not saved yet (crate::view)
    pub moved_breakpoints: std::collections::BTreeSet<String>,
    /// ---- goes up whenever a document is brought to the front (ui::panes)
    pub shown: u64,
    // ---- editor groups (crate::groups), and modes of the editor (crate::look)
    pub groups: crate::groups::Groups,
    pub look: crate::look::Look,
    command_titles: Vec<String>,
    untitled: usize,
    next_id: u64,
}

impl State {
    pub fn new(command_titles: Vec<&'static str>) -> Self {
        Self {
            docs: vec![],
            active: None,
            explorer: Explorer::default(),
            focus: Focus::Editor,
            find: FindState::default(),
            palette: PaletteState::default(),
            theme: Theme::dark(),
            font_size: 14.0,
            sidebar: true,
            status: None,
            viewport_lines: 30,
            viewport_cols: 100,
            side_view: SideView::Explorer,
            search: Default::default(),
            quick_open: Default::default(),
            debug: crate::debug::DebugState { breakpoints: crate::debug::Breakpoints { windows: cfg!(windows), ..Default::default() }, ..Default::default() },
            prompt: None,
            moved_breakpoints: Default::default(),
            shown: 0,
            groups: Default::default(),
            look: Default::default(),
            command_titles: command_titles.into_iter().map(String::from).collect(),
            untitled: 0,
            next_id: 0,
        }
    }

    pub fn doc(&self) -> Option<&OpenDoc> {
        self.active.and_then(|i| self.docs.get(i))
    }
    pub fn doc_mut(&mut self) -> Option<&mut OpenDoc> {
        self.active.and_then(|i| self.docs.get_mut(i))
    }

    pub fn new_untitled(&mut self) {
        self.untitled += 1;
        self.add(Document::untitled(self.untitled));
    }

    /// Give the active document its title of the last session back ("Untitled-3", or a name of its own).
    pub(crate) fn rename_untitled(&mut self, title: &str) {
        let number = title.strip_prefix("Untitled-").and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..100_000).contains(n));
        let taken = self.docs.iter().any(|d| d.doc.path.is_none() && d.doc.title() == title);
        if let Some(n) = number.filter(|_| !taken) {
            self.untitled = self.untitled.max(n);
            self.doc_mut().into_iter().for_each(|d| d.doc.untitled = n);
        } else if number.is_none() && !title.is_empty() {
            self.doc_mut().into_iter().for_each(|d| d.doc.name = Some(title.into()));
        }
    }

    /// Show a document, reusing the tab when that file is already open.
    pub fn add(&mut self, doc: Document) {
        let at = doc.path.as_ref().and_then(|p| self.docs.iter().position(|d| d.doc.path.as_ref() == Some(p))).unwrap_or_else(|| {
            self.next_id += 1;
            self.docs.push(OpenDoc { id: self.next_id, doc, scroll_top: 0.0, scroll_left: 0.0 });
            self.docs.len() - 1
        });
        self.bring_to_front(at);
        self.shown += 1;
        self.focus = Focus::Editor;
        self.refresh_matches();
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.docs.iter().position(|d| d.id == id)
    }

    pub fn find_open_path(&self, path: &std::path::Path) -> Option<usize> {
        self.docs.iter().position(|d| d.doc.path.as_deref() == Some(path))
    }

    pub fn activate(&mut self, i: usize) {
        if i < self.docs.len() {
            self.bring_to_front(i);
            self.shown += 1;
            self.focus = Focus::Editor;
            self.refresh_matches();
        }
    }

    pub fn cycle_tab(&mut self, forward: bool) {
        if let Some(i) = self.neighbour_tab(forward) {
            self.activate(i);
        }
    }

    /// Close a tab without asking (the view asks about unsaved changes first).
    pub fn close(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        self.settle_groups();
        let front = self.doc().map(|d| d.id);
        let closed = self.docs.remove(i).id;
        // the neighbour in the same group comes to the front
        self.active = None;
        self.active = if front == Some(closed) {
            let g = &self.groups.list[self.groups.focused];
            let at = g.tabs.iter().position(|t| *t == closed).unwrap_or(0);
            let next = g.tabs.get(at + 1).or_else(|| at.checked_sub(1).and_then(|p| g.tabs.get(p))).copied();
            next.and_then(|id| self.index_of(id))
        } else {
            front.and_then(|id| self.index_of(id))
        };
        self.settle_groups();
        self.refresh_matches();
    }

    pub fn set_status(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some((text.into(), error));
    }

    // ---- keyboard

    pub fn type_text(&mut self, s: &str) {
        match self.focus {
            Focus::Editor => {
                let over = self.look.overtype;
                if let Some(d) = self.doc_mut() {
                    if over { d.doc.model.type_over(s) } else { d.doc.model.type_text(s) }
                    d.doc.sync_syntax();
                }
                self.after_doc_edit();
            }
            _ => {
                let single: String = s.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                if let Some(f) = self.field_mut() {
                    f.type_text(&single);
                }
                self.after_field_edit();
            }
        }
    }

    pub fn paste(&mut self, s: &str) {
        if self.focus == Focus::Editor {
            if let Some(d) = self.doc_mut() {
                d.doc.model.paste(s);
                d.doc.sync_syntax();
            }
            self.after_doc_edit();
        } else {
            self.type_text(s);
        }
    }

    pub fn copy_text(&self) -> Option<String> {
        let t = match self.focus {
            Focus::Editor => self.doc()?.doc.model.copy_text(),
            _ => self.field()?.copy_text(),
        };
        Some(t)
    }

    pub fn cut(&mut self) -> Option<String> {
        let t = match self.focus {
            Focus::Editor => {
                let d = self.doc_mut()?;
                let t = d.doc.model.cut();
                d.doc.sync_syntax();
                t
            }
            _ => self.field_mut()?.cut(),
        };
        if self.focus == Focus::Editor {
            self.after_doc_edit();
        } else {
            self.after_field_edit();
        }
        Some(t)
    }

    pub fn edit(&mut self, cmd: EditCmd) -> Outcome {
        match self.focus {
            Focus::Editor => self.edit_doc(cmd),
            Focus::Palette => return self.edit_palette(cmd),
            Focus::Find | Focus::Replace => self.edit_find(cmd),
            Focus::Search(_) | Focus::QuickOpen | Focus::Debug(_) => return self.edit_feature_field(cmd),
            Focus::Explorer => return self.edit_explorer(cmd),
            Focus::Prompt => return self.edit_prompt(cmd),
        }
        Outcome::Done
    }

    fn edit_doc(&mut self, cmd: EditCmd) {
        // ---- block select mode, and the tab stops of a snippet (crate::look)
        if self.edit_box(cmd) || self.edit_stops(cmd) {
            return;
        }
        if cmd == EditCmd::Escape {
            let multi = self.doc().is_some_and(|d| d.doc.model.selections().len() > 1);
            if multi {
                if let Some(d) = self.doc_mut() {
                    d.doc.model.collapse_to_primary();
                }
            } else if self.find.open {
                self.find.open = false;
                self.find.matches.clear();
            }
            self.reveal_caret();
            return;
        }
        let page = self.viewport_lines.saturating_sub(1).max(1);
        let Some(d) = self.doc_mut() else { return };
        let comment = d.doc.comment_style();
        let partner = if cmd == EditCmd::GoToBracket { d.doc.model.matching_bracket(d.doc.model.primary().head, |b| d.doc.is_literal(b)) } else { None };
        let (m, view) = (&mut d.doc.model, &d.doc.view);
        match cmd {
            EditCmd::MoveLines(down) => m.move_lines(down),
            EditCmd::CopyLines(down) => m.copy_lines(down),
            EditCmd::ToggleComment => match comment {
                Some(style) => m.toggle_comment(style),
                None => return self.set_status("This kind of file has no comments", false),
            },
            EditCmd::GoToBracket => {
                if let Some((_, partner)) = partner {
                    m.set_caret(partner);
                }
            }
            EditCmd::Move(Motion::PageUp(_), ext) => m.move_carets_on(view, Motion::PageUp(page), ext),
            EditCmd::Move(Motion::PageDown(_), ext) => m.move_carets_on(view, Motion::PageDown(page), ext),
            EditCmd::Move(motion, ext) => m.move_carets_on(view, motion, ext),
            EditCmd::Backspace => m.backspace(),
            EditCmd::Delete => m.delete_forward(),
            EditCmd::DeleteWordLeft => m.delete_word_left(),
            EditCmd::DeleteWordRight => m.delete_word_right(),
            EditCmd::Enter | EditCmd::ShiftEnter => m.newline(),
            EditCmd::Tab => m.indent(),
            EditCmd::Outdent => m.outdent(),
            EditCmd::Undo => {
                m.undo();
            }
            EditCmd::Redo => {
                m.redo();
            }
            EditCmd::SelectAll => m.select_all(),
            EditCmd::SelectNextOccurrence => m.select_next_occurrence(),
            EditCmd::SelectAllOccurrences => m.select_all_occurrences(),
            EditCmd::AddCaretAbove => m.add_caret_vertical(false),
            EditCmd::AddCaretBelow => m.add_caret_vertical(true),
            EditCmd::DeleteLine => m.delete_lines(),
            EditCmd::Escape => {}
        }
        d.doc.sync_syntax();
        self.settle_carets(if let EditCmd::Move(motion, ext) = cmd { Some((motion, ext)) } else { None });
        self.after_doc_edit();
    }

    fn edit_palette(&mut self, cmd: EditCmd) -> Outcome {
        let n = self.palette.items.len();
        match cmd {
            EditCmd::Move(Motion::Up, _) => self.palette.selected = (self.palette.selected + n.max(1) - 1) % n.max(1),
            EditCmd::Move(Motion::Down, _) => self.palette.selected = (self.palette.selected + 1) % n.max(1),
            EditCmd::Enter | EditCmd::ShiftEnter => {
                let chosen = self.palette.items.get(self.palette.selected).copied();
                self.close_palette();
                return chosen.map_or(Outcome::Done, Outcome::RunCommand);
            }
            EditCmd::Escape => self.close_palette(),
            other => {
                field_edit(&mut self.palette.query, other);
                self.after_field_edit();
            }
        }
        Outcome::Done
    }

    fn edit_find(&mut self, cmd: EditCmd) {
        match cmd {
            EditCmd::Enter if self.focus == Focus::Replace => self.replace_next(),
            EditCmd::Enter => self.find_step(false),
            EditCmd::ShiftEnter => self.find_step(true),
            EditCmd::Escape => {
                self.find.open = false;
                self.find.matches.clear();
                self.focus = Focus::Editor;
            }
            EditCmd::Tab | EditCmd::Outdent => {
                if self.find.replace {
                    self.focus = if self.focus == Focus::Find { Focus::Replace } else { Focus::Find };
                }
            }
            other => {
                if let Some(f) = self.field_mut() {
                    field_edit(f, other);
                }
                self.after_field_edit();
            }
        }
    }

    /// The text model that receives typed text: the active document or the focused field.
    pub fn target(&self) -> Option<&EditorModel> {
        match self.focus {
            Focus::Editor => self.doc().map(|d| &d.doc.model),
            _ => self.field(),
        }
    }

    pub fn target_mut(&mut self) -> Option<&mut EditorModel> {
        match self.focus {
            Focus::Editor => self.doc_mut().map(|d| &mut d.doc.model),
            _ => self.field_mut(),
        }
    }

    fn field(&self) -> Option<&EditorModel> {
        match self.focus {
            Focus::Palette => Some(&self.palette.query),
            Focus::Find => Some(&self.find.query),
            Focus::Replace => Some(&self.find.replacement),
            Focus::Search(_) | Focus::QuickOpen | Focus::Debug(_) => self.feature_field(),
            Focus::Prompt => self.prompt.as_ref().map(|p| &p.query),
            Focus::Editor | Focus::Explorer => None,
        }
    }

    fn field_mut(&mut self) -> Option<&mut EditorModel> {
        match self.focus {
            Focus::Palette => Some(&mut self.palette.query),
            Focus::Find => Some(&mut self.find.query),
            Focus::Replace => Some(&mut self.find.replacement),
            Focus::Search(_) | Focus::QuickOpen | Focus::Debug(_) => self.feature_field_mut(),
            Focus::Prompt => self.prompt.as_mut().map(|p| &mut p.query),
            Focus::Editor | Focus::Explorer => None,
        }
    }

    fn after_field_edit(&mut self) {
        match self.focus {
            Focus::Palette => {
                let q = self.palette.query.text();
                self.palette.items = workspace::filter(&self.command_titles.iter().map(String::as_str).collect::<Vec<_>>(), &q);
                self.palette.selected = 0;
            }
            Focus::Find => {
                self.refresh_matches();
                self.find_from_caret();
            }
            Focus::QuickOpen => self.quick_open.refilter(),
            Focus::Prompt => self.prompt.iter_mut().for_each(|p| p.refilter()),
            _ => {}
        }
    }

    /// The active document was edited outside [`State::edit`] (a completion was accepted).
    pub fn document_edited(&mut self) {
        if let Some(d) = self.doc_mut() {
            d.doc.sync_syntax();
        }
        self.after_doc_edit();
    }

    /// Run `f` on the active document as an editing command: highlighting, matches and the caret follow.
    pub fn change_doc<R>(&mut self, f: impl FnOnce(&mut Document) -> R) -> Option<R> {
        let r = f(&mut self.doc_mut()?.doc);
        self.document_edited();
        Some(r)
    }

    fn after_doc_edit(&mut self) {
        self.look.end_box();
        self.sync_breakpoints();
        if self.find.open {
            self.refresh_matches();
        }
        self.reveal_caret();
    }

    // ---- palette

    pub fn open_palette(&mut self) {
        self.palette.open = true;
        self.palette.query = EditorModel::default();
        self.palette.items = (0..self.command_titles.len()).collect();
        self.palette.selected = 0;
        self.focus = Focus::Palette;
    }

    pub fn close_palette(&mut self) {
        self.palette.open = false;
        self.focus = Focus::Editor;
    }

    pub fn command_title(&self, i: usize) -> &str {
        self.command_titles.get(i).map_or("", String::as_str)
    }

    /// ---- the commands of extensions come and go (ui::ext_host)
    pub fn set_command_titles(&mut self, titles: Vec<String>) {
        self.command_titles = titles;
        // the list can change while the palette is open, such as right after the start
        self.palette.items = if self.palette.open { workspace::filter(&self.command_titles.iter().map(String::as_str).collect::<Vec<_>>(), &self.palette.query.text()) } else { vec![] };
        self.palette.selected = 0;
    }

    // ---- find / replace

    /// Open the find bar, seeded with the selected text (single-line selections only).
    pub fn open_find(&mut self, replace: bool) {
        let seed = self.doc().map(|d| d.doc.model.slice(d.doc.model.primary().range())).filter(|s| !s.is_empty() && !s.contains('\n'));
        self.find.open = true;
        self.find.replace = replace;
        if let Some(s) = seed {
            self.find.query = EditorModel::new(&s);
        }
        self.find.query.select_all();
        self.focus = if replace && self.find.query.len_chars() > 0 { Focus::Replace } else { Focus::Find };
        self.refresh_matches();
    }

    pub fn toggle_option(&mut self, which: FindToggle) {
        let o = &mut self.find.opts;
        match which {
            FindToggle::Case => o.case_sensitive = !o.case_sensitive,
            FindToggle::Word => o.whole_word = !o.whole_word,
            FindToggle::Regex => o.regex = !o.regex,
        }
        self.refresh_matches();
    }

    pub fn refresh_matches(&mut self) {
        self.find.matches.clear();
        self.find.error = None;
        if !self.find.open {
            return;
        }
        let q = self.find.query.text();
        let opts = self.find.opts;
        let Some(d) = self.active.and_then(|i| self.docs.get(i)) else { return };
        match crate::editor::find::find_all(d.doc.model.rope(), &q, opts) {
            Ok(m) => self.find.matches = m,
            Err(e) => self.find.error = Some(e),
        }
    }

    fn find_from_caret(&mut self) {
        let Some(d) = self.active.and_then(|i| self.docs.get_mut(i)) else { return };
        let caret = d.doc.model.primary().start();
        if let Some(i) = crate::editor::find::next_index(&self.find.matches, caret) {
            let m = self.find.matches[i].clone();
            d.doc.model.set_selections(vec![crate::editor::Selection::new(m.start, m.end)], 0);
            self.reveal_caret();
        }
    }

    pub fn find_step(&mut self, backwards: bool) {
        let (q, opts) = (self.find.query.text(), self.find.opts);
        let Some(d) = self.doc_mut() else { return };
        let r = d.doc.model.find_next(&q, opts, backwards);
        self.report_find(r);
        self.reveal_caret();
    }

    pub fn replace_next(&mut self) {
        let (q, rep, opts) = (self.find.query.text(), self.find.replacement.text(), self.find.opts);
        let Some(d) = self.doc_mut() else { return };
        let r = d.doc.model.replace_next(&q, &rep, opts);
        d.doc.sync_syntax();
        self.report_find(r);
        self.after_doc_edit();
    }

    pub fn replace_all(&mut self) {
        let (q, rep, opts) = (self.find.query.text(), self.find.replacement.text(), self.find.opts);
        let Some(d) = self.doc_mut() else { return };
        let r = d.doc.model.replace_all(&q, &rep, opts);
        d.doc.sync_syntax();
        match r {
            Ok(n) => self.set_status(format!("Replaced {n} occurrence{}", if n == 1 { "" } else { "s" }), false),
            Err(e) => self.set_status(e, true),
        }
        self.after_doc_edit();
    }

    fn report_find(&mut self, r: Result<Option<(usize, usize)>, String>) {
        match r {
            Ok(Some(_)) => self.status = None,
            Ok(None) => self.set_status("No results", false),
            Err(e) => self.set_status(e, true),
        }
    }

    /// "3 of 12" for the find bar.
    pub fn match_label(&self) -> String {
        if let Some(e) = &self.find.error {
            return e.clone();
        }
        if self.find.matches.is_empty() {
            return if self.find.query.len_chars() == 0 { String::new() } else { "No results".into() };
        }
        let sel = self.doc().map(|d| d.doc.model.primary().range());
        match sel.and_then(|s| self.find.matches.iter().position(|m| *m == s)) {
            Some(i) => format!("{} of {}", i + 1, self.find.matches.len()),
            None => format!("{} results", self.find.matches.len()),
        }
    }

    // ---- scrolling

    /// Scroll so the primary caret is visible, with a row of margin. A folded region around a caret is opened.
    pub fn reveal_caret(&mut self) {
        self.settle_carets(None);
        let (lines, cols) = (self.viewport_lines.max(1) as f32, self.viewport_cols.max(1) as f32);
        let Some(d) = self.doc_mut() else { return };
        let head = d.doc.model.primary().head;
        let row = d.doc.view.row_of(&d.doc.model, head).0 as f32;
        if row < d.scroll_top {
            d.scroll_top = row;
        } else if row + 1.0 > d.scroll_top + lines - 1.0 {
            d.scroll_top = (row + 2.0 - lines).max(0.0);
        }
        if d.doc.view.wrap().is_some() {
            d.scroll_left = 0.0;
            return;
        }
        let col = d.doc.model.display_col(head) as f32;
        if col < d.scroll_left {
            d.scroll_left = (col - 4.0).max(0.0);
        } else if col > d.scroll_left + cols - 2.0 {
            d.scroll_left = col - cols + 8.0;
        }
    }

    pub fn scroll_by(&mut self, lines: f32, cols: f32) {
        let vis = self.viewport_lines as f32;
        let Some(d) = self.doc_mut() else { return };
        let max_top = (d.doc.view.row_count(d.doc.model.rope()) as f32 - vis / 2.0).max(0.0);
        d.scroll_top = (d.scroll_top + lines).clamp(0.0, max_top);
        d.scroll_left = if d.doc.view.wrap().is_some() { 0.0 } else { (d.scroll_left + cols).max(0.0) };
    }
}

/// What the side bar shows; the activity bar switches it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SideView {
    Explorer,
    Search,
    Debug,
    // ---- Source Control (ui::scm_view)
    Git,
    // ---- AI Assistant (ui::ai_view), Remote (ui::remote_view), Extensions (ui::extensions_view)
    Ai,
    Remote,
    Extensions,
    // ---- Outline, Clip Library, Macros & Tools (ui::side_views)
    Outline,
    Clips,
    Macros,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindToggle {
    Case,
    Word,
    Regex,
}

/// Single-line text fields share the editor model; commands that make no sense there are ignored.
pub(crate) fn field_edit(m: &mut EditorModel, cmd: EditCmd) {
    match cmd {
        EditCmd::Move(motion @ (Motion::Left | Motion::Right | Motion::WordLeft | Motion::WordRight | Motion::LineStart | Motion::LineEnd), ext) => m.move_carets(motion, ext),
        EditCmd::Move(Motion::DocStart | Motion::Up | Motion::PageUp(_), ext) => m.move_carets(Motion::DocStart, ext),
        EditCmd::Move(_, ext) => m.move_carets(Motion::DocEnd, ext),
        EditCmd::Backspace => m.backspace(),
        EditCmd::Delete => m.delete_forward(),
        EditCmd::DeleteWordLeft => m.delete_word_left(),
        EditCmd::DeleteWordRight => m.delete_word_right(),
        EditCmd::Undo => {
            m.undo();
        }
        EditCmd::Redo => {
            m.redo();
        }
        EditCmd::SelectAll => m.select_all(),
        _ => {}
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
