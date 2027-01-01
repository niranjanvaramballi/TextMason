//! Tabs that are not text documents: comparisons, merges, the commit graph, previews, the hex view. They sit after the
//! documents in the tab strip and take the editor's place while one of them is in front.
use super::editor_element::hex;
use super::quick_pick::QuickPick;
use super::results_view::Results;
use super::workbench::Workbench;
use crate::state::Focus;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, px, svg, AnyElement, AnyView, App, Context, Div, Entity, FocusHandle, Focusable, Global, MouseButton, SharedString, Window};
use std::path::PathBuf;
use std::sync::OnceLock;

pub struct Pane {
    pub id: u64,
    pub title: String,
    pub view: AnyView,
    focus: FocusHandle,
}

#[derive(Default)]
pub struct Panes {
    pub open: Vec<Pane>,
    /// Id of the pane in front; `None` while a document is.
    active: Option<u64>,
    next_id: u64,
    /// [`crate::state::State::shown`] when the pane came to the front: a document opened since then covers it.
    shown: u64,
}

/// The colours for views that are not drawn by the workbench itself.
struct Colours(Theme);
impl Global for Colours {}

pub fn theme(cx: &App) -> Theme {
    cx.try_global::<Colours>().map_or(Theme::dark(), |c| c.0)
}

/// The font of everything but code. On Linux GPUI's own choice is a font few systems have, and the one it falls back to
/// is never bold, so the first installed one of these is named; elsewhere it is the system's font.
pub(super) fn ui_font(cx: &App) -> SharedString {
    static NAME: OnceLock<SharedString> = OnceLock::new();
    const LINUX: [&str; 8] = ["Inter", "Adwaita Sans", "Cantarell", "Ubuntu", "Noto Sans", "Open Sans", "DejaVu Sans", "Liberation Sans"];
    let find = || {
        let installed = if cfg!(target_os = "linux") { cx.text_system().all_font_names() } else { vec![] };
        LINUX.into_iter().find(|n| installed.iter().any(|i| i == n)).unwrap_or(".SystemUIFont").into()
    };
    NAME.get_or_init(find).clone()
}

/// State of the features that live in modules of their own (this one, `results_view`, `lsp_tools`, `git_view` …).
pub struct Tools {
    pub pick: Entity<QuickPick>,
    pub panes: Panes,
    pub results: Results,
    /// The first block of Compare Selections, when only one was selected.
    pub pending_selection: Option<super::diff_pane::Side>,
    pub git: super::git_view::GitUi,
    pub ext: super::ext_host::ExtHost,
    pub notices: super::notices::Notices,
    pub menu: Option<super::context_menu::ContextMenu>,
    /// Stands beside the editor, not in its place.
    pub preview: Option<Entity<super::preview_pane::PreviewPane>>,
    /// The user said that unsaved merges and hex edits may go; the window is closing.
    leaving: bool,
    /// The document and version whose blame is asked for again soon.
    pub(super) blame_wait: Option<(u64, u64)>,
}

impl Tools {
    pub fn new(workbench_focus: &FocusHandle, theme: Theme, cx: &mut Context<Workbench>) -> Self {
        cx.set_global(Colours(theme));
        let wf = workbench_focus.clone();
        Self { pick: cx.new(|cx| QuickPick::new(wf, theme, cx)), panes: Panes::default(), results: Results::default(), pending_selection: None, git: Default::default(), ext: Default::default(), notices: Default::default(), menu: None, preview: None, leaving: false, blame_wait: None }
    }
}

impl Workbench {
    /// Per-frame upkeep: colours, and which of the pane and the workbench's own fields has the keyboard.
    pub(super) fn panes_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.state.theme;
        if theme(cx) != t {
            cx.set_global(Colours(t));
        }
        self.tools.pick.update(cx, |p, _| p.theme = t);
        if self.state.shown != self.tools.panes.shown {
            self.tools.panes.active = None;
        }
        self.compare_sync(cx);
        self.preview_sync(cx);
        self.blame_sync(cx);
        self.ext_sync(cx);
        let Some(pane) = self.pane_in_front() else { return };
        // a field of the workbench (command palette, Find in Files …) takes the keyboard from the pane and gives it
        // back; typing must never reach the document behind the pane
        let editor = self.state.focus == Focus::Editor;
        let target = if editor && self.focus_handle.is_focused(window) {
            Some(pane.focus.clone())
        } else if !editor && pane.focus.contains_focused(window, cx) {
            Some(self.focus_handle.clone())
        } else {
            None
        };
        if let Some(target) = target {
            window.defer(cx, move |w, cx| w.focus(&target, cx));
        }
    }

    pub fn pane_in_front(&self) -> Option<&Pane> {
        let p = &self.tools.panes;
        p.active.filter(|_| p.shown == self.state.shown).and_then(|id| p.open.iter().find(|x| x.id == id))
    }

    /// The file shown in front, when it is one: of the document, or of the hex view or large file viewer over it.
    pub(super) fn file_in_front(&self, cx: &App) -> Option<PathBuf> {
        if self.pane_in_front().is_none() {
            return self.state.doc()?.doc.path.clone();
        }
        let hex = self.front::<super::hex_pane::HexPane>().map(|v| v.read(cx).path.clone());
        hex.or_else(|| self.front::<super::large_view::LargeView>().map(|v| v.read(cx).path.clone()))
    }

    /// The pane in front, when it is a `V`.
    pub fn front<V: Render>(&self) -> Option<Entity<V>> {
        self.pane_in_front()?.view.clone().downcast().ok()
    }

    /// Open panes that are a `V`, with their ids.
    pub fn panes_of<V: Render>(&self) -> Vec<(u64, Entity<V>)> {
        self.tools.panes.open.iter().filter_map(|p| Some((p.id, p.view.clone().downcast().ok()?))).collect()
    }

    pub fn open_pane<V: Render + Focusable>(&mut self, title: impl Into<String>, view: Entity<V>, cx: &mut Context<Self>) -> u64 {
        let p = &mut self.tools.panes;
        p.next_id += 1;
        let id = p.next_id;
        p.open.push(Pane { id, title: title.into(), focus: view.focus_handle(cx), view: view.into() });
        self.show_pane(id, cx);
        id
    }

    pub fn show_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        self.features.settings.model.open = false;
        self.tools.panes.active = Some(id);
        self.tools.panes.shown = self.state.shown;
        // from a field such as the search box the keyboard goes to the pane
        self.state.focus = Focus::Editor;
        cx.notify();
    }

    /// Close without asking.
    pub fn drop_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        let p = &mut self.tools.panes;
        let was_front = p.active == Some(id);
        p.open.retain(|x| x.id != id);
        if was_front {
            p.active = None;
            // the keyboard was in the view that is gone
            self.features.dialog.update(cx, |d, cx| if !d.is_open() { d.return_focus(cx) });
        }
        cx.notify();
    }

    /// Close All (ui::files): every pane, asking where one has something to ask.
    pub(super) fn tools_close_panes(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self.tools.panes.open.iter().map(|p| p.id).collect();
        ids.into_iter().for_each(|id| self.close_pane(id, cx));
    }

    /// What would be lost with each pane: the question to ask, and the detail below it.
    fn unsaved_panes(&self, cx: &App) -> Vec<(u64, String, String)> {
        let merges = self.panes_of::<super::merge_pane::MergePane>().into_iter().filter(|(_, p)| p.read(cx).session.dirty);
        let merges = merges.map(|(id, _)| (id, "Close this merge without saving the result?".to_string(), "Your decisions will be lost.".to_string()));
        let bytes = self.panes_of::<super::hex_pane::HexPane>().into_iter().filter(|(_, p)| !p.read(cx).edits.is_empty());
        merges.chain(bytes.map(|(id, p)| (id, "Close the hex view without saving?".to_string(), format!("{} changed byte(s) of {} will be lost.", p.read(cx).edits.len(), p.read(cx).path.display())))).collect()
    }

    /// Close a pane; a merge or hex view with changes that are not saved asks first.
    pub fn close_pane(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((_, question, detail)) = self.unsaved_panes(cx).into_iter().find(|p| p.0 == id) else { return self.drop_pane(id, cx) };
        self.flow(cx, move |f| async move {
            f.confirm(question, "Close", detail).await.then_some(())?;
            f.update(|w, cx| w.drop_pane(id, cx))
        });
    }

    /// True when the window must stay open for now, because panes hold unsaved work and the user is being asked.
    pub(super) fn panes_hold_window(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved = self.unsaved_panes(cx);
        let Some((id, ..)) = unsaved.first().filter(|_| !self.tools.leaving) else { return false };
        self.show_pane(*id, cx);
        self.flow(cx, move |f| async move {
            let detail = unsaved.into_iter().map(|(_, _, d)| d).collect::<Vec<_>>().join("\n");
            f.confirm("Close the window without saving?", "Close", detail).await.then_some(())?;
            f.update(|w, cx| {
                w.tools.leaving = true;
                w.in_window(cx, |w, window, cx| {
                    w.quit(window, cx);
                    // unsaved documents can still keep the window open
                    w.tools.leaving = false;
                });
            })
        });
        true
    }

    pub(super) fn pane_tabs(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let front = self.pane_in_front().map(|p| p.id);
        self.tools
            .panes
            .open
            .iter()
            .map(|p| {
                let (id, active) = (p.id, front == Some(p.id));
                div()
                    .id(("pane-tab", id as usize))
                    .debug_selector(|| format!("pane-tab-{}", p.title))
                    .flex_none()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl_3()
                    .pr_2()
                    .border_r_1()
                    .border_t_2()
                    .border_color(hex(if active { t.accent } else { t.border }))
                    .bg(hex(if active { t.tab_active_bg } else { t.tab_bg }))
                    .text_color(hex(if active { t.fg } else { t.muted }))
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .child(p.title.clone())
                    .child(
                        div()
                            .id(("pane-close", id as usize))
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|s| s.bg(hex(t.hover)))
                            .child(svg().path("icons/close.svg").size(px(12.)).text_color(hex(t.muted)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_pane(id, cx);
                            })),
                    )
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.close_pane(id, cx)))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_pane(id, cx)))
                    .into_any_element()
            })
            .collect()
    }

    /// What stands in the editor's place, if a pane does.
    pub(super) fn pane_body(&self, t: &Theme) -> Option<Div> {
        let p = self.pane_in_front()?;
        Some(div().flex_1().min_h_0().flex().flex_col().bg(hex(t.bg)).child(p.view.clone()))
    }
}
