//! The menu bar: the system's own on macOS, one drawn in the title bar elsewhere. Both show [`crate::menu::MENUS`].
use super::actions;
use super::editor_element::hex;
use super::workbench::Workbench;
use crate::menu::{title_of, Item, MENUS};
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{deferred, div, px, AnyElement, Context, Div, MouseButton, Subscription, Window};
use std::path::PathBuf;

const ROW: f32 = 22.0;
const LINE: f32 = 9.0;
const WIDTH: f32 = 340.0;
const BAR: f32 = 30.0;

#[derive(Default)]
pub struct MenuBar {
    /// The open menus from left to right: the number of the menu in the bar, then the rows opened in each.
    pub open: Vec<usize>,
    /// The row the keyboard is on, in the last open menu.
    at: Option<usize>,
    keys: Option<Subscription>,
}

/// A row of an open menu.
enum Row {
    Line,
    Menu(&'static str),
    Command(&'static str, &'static str),
    Path(PathBuf, bool),
    ClearRecent,
}

fn label_width(label: &str) -> f32 {
    label.chars().count() as f32 * 7.5 + 16.0
}

fn height(rows: &[Row]) -> f32 {
    rows.iter().map(|r| if matches!(r, Row::Line) { LINE } else { ROW }).sum::<f32>() + 10.0
}

impl Workbench {
    pub fn toggle_menu(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.ed.menu.open.first() == Some(&i) { self.close_menus(cx) } else { self.open_menu(vec![i], cx) }
    }

    fn open_menu(&mut self, open: Vec<usize>, cx: &mut Context<Self>) {
        self.ed.menu.open = open;
        self.ed.menu.at = None;
        if self.ed.menu.keys.is_none() {
            let me = cx.weak_entity();
            // an open menu has the keyboard
            self.ed.menu.keys = Some(cx.intercept_keystrokes(move |e, window, cx| {
                let _ = me.update(cx, |w, cx| w.key_in_menu(&e.keystroke.key, window, cx));
                cx.stop_propagation();
            }));
        }
        cx.notify();
    }

    pub fn close_menus(&mut self, cx: &mut Context<Self>) {
        self.ed.menu = MenuBar::default();
        cx.notify();
    }

    /// The rows of the `depth`-th open menu.
    fn menu_rows(&self, depth: usize) -> Vec<Row> {
        let Some((_, mut items)) = self.ed.menu.open.first().and_then(|i| MENUS.get(*i)) else { return vec![] };
        for row in self.ed.menu.open.iter().skip(1).take(depth) {
            match items.get(*row) {
                Some(Item::Menu(_, inner)) => items = inner,
                Some(Item::Recent(_)) => return self.recent_rows(),
                _ => return vec![],
            }
        }
        items.iter().map(|i| match i {
            Item::Command(l, id) => Row::Command(l, id),
            Item::Menu(l, _) | Item::Recent(l) => Row::Menu(l),
            Item::Separator => Row::Line,
        }).collect()
    }

    fn recent_rows(&self) -> Vec<Row> {
        let (folders, files) = self.recent_paths();
        let mut out: Vec<Row> = folders.into_iter().take(10).map(|p| Row::Path(p, true)).collect();
        out.push(Row::Line);
        out.extend(files.into_iter().take(15).map(|p| Row::Path(p, false)));
        out.extend([Row::Line, Row::ClearRecent]);
        out
    }

    fn key_in_menu(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let depth = self.ed.menu.open.len().saturating_sub(1);
        let rows = self.menu_rows(depth);
        let n = rows.len();
        let step = |from: Option<usize>, down: bool| {
            let start = from.unwrap_or(if down { n - 1 } else { 0 });
            (1..=n).map(|k| if down { (start + k) % n } else { (start + n - k) % n }).find(|i| !matches!(rows[*i], Row::Line))
        };
        let on_menu = self.ed.menu.at.filter(|i| matches!(rows.get(*i), Some(Row::Menu(_))));
        let first = self.ed.menu.open.first().copied().unwrap_or(0);
        cx.notify();
        match key {
            "down" | "up" if n > 0 => self.ed.menu.at = step(self.ed.menu.at, key == "down"),
            "left" if depth > 0 => self.ed.menu.at = self.ed.menu.open.pop(),
            "right" | "enter" if on_menu.is_some() => {
                let mut open = self.ed.menu.open.clone();
                open.extend(on_menu);
                self.open_menu(open, cx);
                self.ed.menu.at = Some(0);
            }
            "left" => self.open_menu(vec![(first + MENUS.len() - 1) % MENUS.len()], cx),
            "right" => self.open_menu(vec![(first + 1) % MENUS.len()], cx),
            "enter" => {
                if let Some(i) = self.ed.menu.at {
                    self.run_menu_row(i, window, cx);
                }
            }
            "escape" => self.close_menus(cx),
            _ => {}
        }
    }

    /// A click or Enter on a row of the last open menu.
    fn run_menu_row(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.menu_rows(self.ed.menu.open.len().saturating_sub(1)).into_iter().nth(i);
        self.close_menus(cx);
        match row {
            Some(Row::Command(_, id)) => {
                // through the action, so that macros record it and extensions' keys see it like a key press
                let make = title_of(id).and_then(|t| actions::table().into_iter().find(|c| c.0 == t));
                match make {
                    Some((_, _, make)) => {
                        window.focus(&self.focus_handle, cx);
                        window.dispatch_action(make(), cx);
                    }
                    None => self.report("This command is not available in the native app yet", true, cx),
                }
            }
            Some(Row::Path(p, folder)) => if folder { self.open_folder(p, cx) } else { self.open_path(p, cx) },
            Some(Row::ClearRecent) => self.clear_recent(cx),
            _ => {}
        }
    }

    /// The labels in the title bar.
    pub(super) fn menu_bar_labels(&self, t: &Theme, cx: &mut Context<Self>) -> Div {
        let open = self.ed.menu.open.first().copied();
        div().h_full().flex().items_center().children(MENUS.iter().enumerate().map(|(i, (label, _))| {
            div()
                .id(("menu-bar", i))
                .debug_selector(|| format!("menu-bar-{label}"))
                .w(px(label_width(label)))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .text_color(hex(t.fg))
                .when(open == Some(i), |d| d.bg(hex(t.selection)))
                .hover(|s| s.bg(hex(t.hover)))
                .child(*label)
                .on_mouse_down(MouseButton::Left, cx.listener(move |w, _, _, cx| {
                    cx.stop_propagation();
                    w.toggle_menu(i, cx);
                }))
                // with one menu open, pointing at another opens that
                .on_mouse_move(cx.listener(move |w, _, _, cx| {
                    if w.ed.menu.open.first().is_some_and(|o| *o != i) {
                        w.open_menu(vec![i], cx);
                    }
                }))
        }))
    }

    /// The open menus, over everything else.
    pub(super) fn open_menus(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = *self.ed.menu.open.first()?;
        let size = window.viewport_size();
        let (wide, high) = (f32::from(size.width), f32::from(size.height));
        let keys = self.shortcuts();
        let mut left = MENUS.iter().take(first).map(|(l, _)| label_width(l)).sum::<f32>() + 4.0;
        let mut top = BAR;
        let mut columns = vec![];
        for depth in 0..self.ed.menu.open.len() {
            let rows = self.menu_rows(depth);
            let tall = height(&rows).min(high - BAR);
            if depth > 0 {
                let row = self.ed.menu.open[depth];
                let above: f32 = self.menu_rows(depth - 1).iter().take(row).map(|r| if matches!(r, Row::Line) { LINE } else { ROW }).sum();
                top += above;
                // to the left when there is no room on the right
                left = if left + 2.0 * WIDTH > wide && left >= WIDTH { left - WIDTH } else { left + WIDTH - 4.0 };
            }
            top = top.min(high - tall).max(BAR);
            let (open, last) = (self.ed.menu.open.get(depth + 1).copied(), depth + 1 == self.ed.menu.open.len());
            let list = rows.into_iter().enumerate().map(|(i, r)| self.menu_row(depth, i, r, open == Some(i) || (last && self.ed.menu.at == Some(i)), &keys, t, cx)).collect::<Vec<_>>();
            columns.push(
                div()
                    .id(("menu-column", depth))
                    .occlude()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(WIDTH))
                    .max_h(px(high - BAR))
                    .overflow_y_scroll()
                    .py_1()
                    .bg(hex(t.sidebar_bg))
                    .border_1()
                    .border_color(hex(t.border))
                    .shadow_lg()
                    .text_size(px(12.))
                    .children(list),
            );
        }
        let veil = div().absolute().left_0().top(px(BAR)).size_full().occlude().on_mouse_down(MouseButton::Left, cx.listener(|w, _, _, cx| w.close_menus(cx)));
        Some(deferred(div().absolute().top_0().left_0().size_full().child(veil).children(columns)).with_priority(2).into_any_element())
    }

    #[allow(clippy::too_many_arguments)]
    fn menu_row(&self, depth: usize, i: usize, r: Row, lit: bool, keys: &[(&'static str, String)], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (label, right, there) = match &r {
            Row::Line => return div().h(px(1.)).my_1().bg(hex(t.border)).into_any_element(),
            Row::Menu(l) => (l.to_string(), "▸".to_string(), true),
            Row::Command(l, id) => {
                let title = title_of(id);
                (l.to_string(), title.and_then(|t| keys.iter().find(|(k, _)| *k == t)).map_or(String::new(), |(_, k)| k.split(", ").next().unwrap_or_default().into()), title.is_some())
            }
            Row::Path(p, _) => (p.to_string_lossy().into_owned(), String::new(), true),
            Row::ClearRecent => ("Clear Recent Files".into(), String::new(), true),
        };
        let is_menu = matches!(r, Row::Menu(_));
        div()
            .id(gpui::SharedString::from(format!("menu-row-{depth}-{i}")))
            .debug_selector(|| format!("menu-row-{label}"))
            .h(px(ROW))
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .whitespace_nowrap()
            .overflow_hidden()
            .cursor_pointer()
            .text_color(hex(if there { t.fg } else { t.muted }))
            .when(lit, |d| d.bg(hex(t.selection)))
            .hover(|s| s.bg(hex(t.hover)))
            .child(div().overflow_hidden().text_ellipsis().child(label))
            .child(div().flex_none().text_color(hex(t.muted)).child(right))
            .on_mouse_move(cx.listener(move |w, _, _, cx| {
                let open = &w.ed.menu.open;
                let wanted: Vec<usize> = open.iter().take(depth + 1).copied().chain(is_menu.then_some(i)).collect();
                if *open != wanted {
                    w.open_menu(wanted, cx);
                }
            }))
            .on_click(cx.listener(move |w, _, window, cx| {
                if !is_menu {
                    w.ed.menu.open.truncate(depth + 1);
                    w.run_menu_row(i, window, cx);
                }
            }))
            .into_any_element()
    }

    /// The menu bar at the top of the screen (macOS).
    pub(super) fn set_system_menus(&self, cx: &mut Context<Self>) {
        if cfg!(target_os = "macos") {
            cx.set_menus(system_menus());
        }
    }
}

fn system_menus() -> Vec<gpui::Menu> {
    fn command(label: &'static str, id: &str) -> Option<gpui::MenuItem> {
        let title = title_of(id)?;
        let make = actions::table().into_iter().find(|c| c.0 == title)?.2;
        Some(gpui::MenuItem::Action { name: label.into(), action: make(), os_action: None, checked: false, disabled: false })
    }
    fn items(list: &'static [Item]) -> Vec<gpui::MenuItem> {
        list.iter()
            .filter_map(|i| match i {
                Item::Separator => Some(gpui::MenuItem::separator()),
                Item::Menu(l, inner) => Some(gpui::MenuItem::submenu(gpui::Menu::new(*l).items(items(inner)))),
                Item::Recent(_) => command("Open Recent…", "file.openRecent"),
                Item::Command(l, id) => command(l, id),
            })
            .collect()
    }
    // the first menu carries the app's name, whatever it is called here
    let app = gpui::Menu::new("TextMason").items([("About TextMason", "help.about"), ("Settings…", "workbench.openSettings"), ("Quit TextMason", "app.quit")].into_iter().filter_map(|(l, id)| command(l, id)));
    std::iter::once(app).chain(MENUS.iter().map(|(l, list)| gpui::Menu::new(*l).items(items(list)))).collect()
}

#[cfg(all(test, feature = "test-support"))]
#[path = "menu_bar_tests.rs"]
mod tests;
