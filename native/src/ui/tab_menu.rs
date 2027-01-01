//! The menu of the right mouse button on the tab of a document. Its commands are about that tab, whichever document is
//! in front.
use super::context_menu::{ContextMenu, Entry};
use super::workbench::Workbench;
use crate::state::Focus;
use gpui::{ClipboardItem, Context, Pixels, Point, Window};
use std::path::{Path, PathBuf};

impl Workbench {
    pub(super) fn tab_menu(&mut self, id: u64, group: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // the arrow keys reach the menu through the workbench, also from the terminal or a side bar
        window.focus(&self.focus_handle, cx);
        self.state.focus = Focus::Editor;
        self.close_completion();
        self.close_peek();
        let Some(d) = self.state.index_of(id).map(|i| &self.state.docs[i].doc) else { return };
        // "sftp://…" is the name of a file on a server, not a path
        let path = d.path.clone();
        let local = path.clone().filter(|p| !p.to_string_lossy().contains("://"));
        let mut entries = vec![
            Entry::call("Close", move |w, window, cx| {
                w.enter_group(group);
                if let Some(i) = w.state.index_of(id) {
                    w.close_tab(i, window, cx);
                }
            }),
            Entry::call("Close Others", move |w, _, cx| w.on_tab(id, group, cx, |w, cx| w.close_many(true, cx))),
            Entry::call("Close to the Right", move |w, _, cx| w.close_right_of(id, group, cx)),
            Entry::call("Close Saved", move |w, _, cx| w.close_saved(group, cx)),
            Entry::call("Close All", |w, _, cx| w.close_many(false, cx)),
            Entry::line(),
            Entry::call("Clone to Other Group", move |w, _, cx| w.on_tab(id, group, cx, |w, cx| w.clone_to_other_group(cx))),
            Entry::call("Move to Other Group", move |w, _, cx| w.on_tab(id, group, cx, |w, cx| w.move_to_other_group(cx))),
            Entry::line(),
        ];
        if let Some(p) = path {
            let name = p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let relative = self.relative_name(&p);
            entries.push(copy("Copy Full Path", p.to_string_lossy().into_owned()));
            entries.push(copy("Copy Relative Path", relative));
            entries.push(copy("Copy File Name", name));
        }
        if let Some(p) = local {
            let folder = p.parent().map(Path::to_path_buf);
            entries.push(Entry::call("Reveal in File Manager", move |w, _, cx| w.reveal_file(p, cx)));
            entries.extend(folder.map(|f| Entry::call("Open Containing Folder as Workspace", move |w, _, cx| w.open_folder(f, cx))));
        }
        if entries.last().is_some_and(|e| !e.label.is_empty()) {
            entries.push(Entry::line());
        }
        entries.push(Entry::call("Compare with Saved", move |w, _, cx| w.on_tab(id, group, cx, |w, cx| w.compare_with_saved(cx))));
        entries.push(Entry::call("Toggle Read-Only", move |w, _, cx| w.on_tab(id, group, cx, |w, cx| w.toggle_read_only(cx))));
        self.tools.menu = Some(ContextMenu::new(at, entries));
        cx.notify();
    }

    /// Run a command that is about the active document for the document of this tab.
    fn on_tab(&mut self, id: u64, group: usize, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Context<Self>)) {
        self.enter_group(group);
        if let Some(i) = self.state.index_of(id) {
            self.state.activate(i);
            self.features.settings.model.open = false;
            f(self, cx);
        }
        cx.notify();
    }

    fn close_right_of(&mut self, id: u64, group: usize, cx: &mut Context<Self>) {
        self.enter_group(group);
        self.state.settle_groups();
        let tabs = &self.state.groups.list[self.state.groups.focused].tabs;
        let ids = tabs.iter().skip_while(|t| **t != id).skip(1).copied().collect();
        // comparisons and previews stand after the documents of the first group
        if group == 0 {
            self.tools_close_panes(cx);
        }
        self.close_tabs(ids, true, cx);
    }

    fn close_saved(&mut self, group: usize, cx: &mut Context<Self>) {
        self.enter_group(group);
        self.state.settle_groups();
        let dirty = self.dirty_docs();
        let ids = self.state.groups.list[self.state.groups.focused].tabs.iter().filter(|t| !dirty.contains(t)).copied().collect();
        self.close_tabs(ids, true, cx);
    }

    fn reveal_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.exists() {
            cx.reveal_path(&path);
        } else {
            self.report(format!("{} is not on disk any more", path.display()), true, cx);
        }
    }
}

fn copy(label: &str, text: String) -> Entry {
    Entry::call(label, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text)))
}

#[cfg(all(test, feature = "test-support"))]
#[path = "tab_menu_tests.rs"]
mod tests;
