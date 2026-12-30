//! Editor groups: one or two sets of tabs side by side. Documents are shared; each group has its own carets, scrolling
//! and folds. [`OpenDoc`] always holds the view of the group with the keyboard, and the other group's view of the same
//! document waits in `Document::parked`, so every command keeps working on "the active document".
use crate::document::ParkedView;
use crate::editor::{DisplayMap, Selection};
use crate::state::{Focus, OpenDoc, State};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub tabs: Vec<u64>,
    pub active: Option<u64>,
}

impl Group {
    fn insert(&mut self, id: u64) {
        if !self.tabs.contains(&id) {
            let at = self.active.and_then(|a| self.tabs.iter().position(|t| *t == a)).map_or(self.tabs.len(), |i| i + 1);
            self.tabs.insert(at, id);
        }
        self.active = Some(id);
    }

    fn remove(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| *t == id) else { return };
        self.tabs.remove(i);
        if self.active == Some(id) {
            self.active = self.tabs.get(i.min(self.tabs.len().saturating_sub(1))).copied();
        }
    }
}

pub struct Groups {
    pub list: Vec<Group>,
    pub focused: usize,
    /// One above the other instead of side by side.
    pub stacked: bool,
    /// Rows the first group is scrolled further than the second while they scroll together.
    pub sync: Option<f32>,
    /// Rows and columns of the group without the keyboard.
    pub other_size: (usize, usize),
    /// Documents by when they were last in front, latest first.
    pub recent: Vec<u64>,
}

impl Default for Groups {
    fn default() -> Self {
        Self { list: vec![Group::default()], focused: 0, stacked: false, sync: None, other_size: (30, 100), recent: vec![] }
    }
}

/// What a group shows of a document.
#[derive(Clone, Copy)]
pub struct GroupView<'a> {
    pub sels: &'a [Selection],
    pub primary: Selection,
    pub view: &'a DisplayMap,
    pub scroll_top: f32,
    pub scroll_left: f32,
}

impl OpenDoc {
    /// Exchange the view in use with the parked one.
    fn swap_views(&mut self) {
        let Some(mut p) = self.doc.parked.take() else { return };
        let m = &mut self.doc.model;
        let now = (m.selections().to_vec(), m.primary_index());
        m.set_selections(std::mem::take(&mut p.sels), p.primary);
        (p.sels, p.primary) = now;
        std::mem::swap(&mut self.doc.view, &mut p.view);
        std::mem::swap(&mut self.scroll_top, &mut p.scroll_top);
        std::mem::swap(&mut self.scroll_left, &mut p.scroll_left);
        self.doc.parked = Some(p);
    }

    fn park(&mut self) {
        let m = &self.doc.model;
        self.doc.parked = Some(ParkedView { sels: m.selections().to_vec(), primary: m.primary_index(), view: DisplayMap::default(), scroll_top: self.scroll_top, scroll_left: self.scroll_left });
    }

    fn view_in(&self, live: bool) -> GroupView<'_> {
        let m = &self.doc.model;
        match self.doc.parked.as_ref().filter(|_| !live) {
            Some(p) => GroupView { sels: &p.sels, primary: p.sels.get(p.primary).copied().unwrap_or(Selection::caret(0)), view: &p.view, scroll_top: p.scroll_top, scroll_left: p.scroll_left },
            None => GroupView { sels: m.selections(), primary: m.primary(), view: &self.doc.view, scroll_top: self.scroll_top, scroll_left: self.scroll_left },
        }
    }
}

impl State {
    pub fn is_split(&self) -> bool {
        self.groups.list.len() > 1
    }

    /// The document a group shows, and how.
    pub fn shown_in(&self, group: usize) -> Option<(&OpenDoc, GroupView<'_>)> {
        let live = group == self.groups.focused;
        let d = if live { self.doc() } else { self.docs.get(self.index_of(self.groups.list.get(group)?.active?)?) }?;
        Some((d, d.view_in(live)))
    }

    /// Bring the groups in line with the documents: closed ones go, new ones belong to the group with the keyboard.
    pub fn settle_groups(&mut self) {
        let ids: Vec<u64> = self.docs.iter().map(|d| d.id).collect();
        let g = &mut self.groups;
        g.recent.retain(|id| ids.contains(id));
        for l in &mut g.list {
            for gone in l.tabs.iter().filter(|t| !ids.contains(t)).copied().collect::<Vec<_>>() {
                l.remove(gone);
            }
        }
        let front = self.active.and_then(|i| ids.get(i).copied());
        if let Some(id) = front {
            g.list[g.focused].insert(id);
            if g.recent.first() != Some(&id) {
                g.recent.retain(|r| *r != id);
                g.recent.insert(0, id);
            }
        }
        for id in &ids {
            if !g.list.iter().any(|l| l.tabs.contains(id)) {
                g.list[g.focused].tabs.push(*id);
            }
        }
        g.list[g.focused].active = front;
        // the second group goes with its last tab
        if g.list.len() > 1 && g.list[1].tabs.is_empty() {
            self.unsplit();
        }
    }

    /// A document comes to the front: in the group with the keyboard, or in the other one when only that has its tab.
    pub(crate) fn bring_to_front(&mut self, i: usize) {
        let Some(id) = self.docs.get(i).map(|d| d.id) else { return };
        let (here, other) = (self.groups.focused, 1 - self.groups.focused.min(1));
        let has = |g: usize| self.groups.list.get(g).is_some_and(|l| l.tabs.contains(&id));
        if !has(here) && has(other) {
            self.focus_group(other);
        }
        self.active = self.index_of(id);
        self.settle_groups();
    }

    pub fn focus_group(&mut self, g: usize) {
        if g == self.groups.focused || g >= self.groups.list.len() {
            return;
        }
        self.settle_groups();
        self.switch_group(g);
    }

    fn switch_group(&mut self, g: usize) {
        if g >= self.groups.list.len() {
            return;
        }
        self.docs.iter_mut().for_each(OpenDoc::swap_views);
        let size = std::mem::replace(&mut self.groups.other_size, (self.viewport_lines, self.viewport_cols));
        (self.viewport_lines, self.viewport_cols) = size;
        self.groups.focused = g;
        self.active = self.groups.list[g].active.and_then(|id| self.index_of(id));
        self.shown += 1;
        self.focus = Focus::Editor;
        self.settle_groups();
        self.refresh_matches();
    }

    fn ensure_split(&mut self) {
        self.settle_groups();
        if !self.is_split() {
            self.groups.list.push(Group::default());
        }
    }

    /// Show the active document in the other group too, and go there.
    pub fn clone_to_other(&mut self) {
        let Some(id) = self.doc().map(|d| d.id) else { return };
        self.ensure_split();
        let other = 1 - self.groups.focused;
        if !self.groups.list[other].tabs.contains(&id) {
            if let Some(d) = self.doc_mut() {
                d.park();
            }
        }
        self.groups.list[other].insert(id);
        self.switch_group(other);
    }

    /// Ctrl+\: a second group with the active document. With two groups already, nothing changes.
    pub fn split(&mut self) {
        if !self.is_split() {
            self.clone_to_other();
        }
    }

    /// Bring a document to the front of a group. `fresh`: it was just added and has no place of its own yet.
    pub fn open_in(&mut self, g: usize, id: u64, fresh: bool) {
        let has = self.groups.list.get(g).is_some_and(|l| l.tabs.contains(&id));
        if has {
            self.focus_group(g);
        }
        self.active = self.index_of(id);
        self.settle_groups();
        if !has && g != self.groups.focused {
            if fresh { self.move_to_other() } else { self.clone_to_other() }
        }
    }

    pub fn move_to_other(&mut self) {
        let Some(id) = self.doc().map(|d| d.id) else { return };
        self.ensure_split();
        let (from, to) = (self.groups.focused, 1 - self.groups.focused);
        if self.groups.list[to].tabs.contains(&id) {
            // it is there already: only this tab goes
            self.groups.list[to].active = Some(id);
            self.remove_tab(id);
            self.focus_group(to);
        } else {
            // the view in use moves along: a document in one group only has nothing parked
            self.groups.list[from].remove(id);
            self.groups.list[to].insert(id);
            self.active = self.groups.list[from].active.and_then(|id| self.index_of(id));
            self.switch_group(to);
        }
    }

    /// Close the active group's tab of a document that the other group shows too. False when it does not.
    pub fn remove_tab(&mut self, id: u64) -> bool {
        let g = self.groups.focused;
        let both = self.is_split() && self.groups.list.iter().all(|l| l.tabs.contains(&id));
        if !both {
            return false;
        }
        if let Some(i) = self.index_of(id) {
            self.docs[i].swap_views();
            self.docs[i].doc.parked = None;
        }
        self.groups.list[g].remove(id);
        self.active = self.groups.list[g].active.and_then(|id| self.index_of(id));
        self.shown += 1;
        self.settle_groups();
        self.refresh_matches();
        true
    }

    /// One group again, with the tabs of both.
    pub fn unsplit(&mut self) {
        if !self.is_split() {
            return;
        }
        let front = self.groups.list[self.groups.focused].active;
        let second = self.groups.list.remove(1);
        for d in &mut self.docs {
            d.doc.parked = None;
        }
        let second_front = second.active;
        let first = &mut self.groups.list[0];
        let more: Vec<u64> = second.tabs.into_iter().filter(|t| !first.tabs.contains(t)).collect();
        first.tabs.extend(more);
        let id = front.or(second_front).or(first.active).or(first.tabs.first().copied());
        first.active = id;
        (self.groups.focused, self.groups.sync) = (0, None);
        self.active = id.and_then(|id| self.index_of(id));
    }

    /// The tab after or before the active one in its group.
    pub(crate) fn neighbour_tab(&mut self, forward: bool) -> Option<usize> {
        self.settle_groups();
        let tabs = &self.groups.list[self.groups.focused].tabs;
        let at = tabs.iter().position(|t| Some(*t) == self.doc().map(|d| d.id))?;
        let n = tabs.len();
        self.index_of(tabs[if forward { (at + 1) % n } else { (at + n - 1) % n }])
    }

    // ---- the group without the keyboard

    pub fn set_other_viewport(&mut self, lines: usize, cols: usize) {
        self.groups.other_size = (lines, cols);
        let Some(i) = self.groups.list.get(1 - self.groups.focused).and_then(|g| g.active).and_then(|id| self.index_of(id)) else { return };
        let doc = &mut self.docs[i].doc;
        let (wrap, tab) = (doc.wrap_mode().columns(cols), doc.model.tab_size);
        let view = doc.parked.as_mut().map_or(&mut doc.view, |p| &mut p.view);
        view.set_wrap(wrap, tab, doc.model.rope());
    }

    /// Scroll one group; the other follows when they scroll together.
    pub fn scroll_group(&mut self, group: usize, lines: f32, cols: f32) {
        if group == self.groups.focused {
            self.scroll_by(lines, cols);
        } else {
            let vis = self.groups.other_size.0;
            let Some((max, wrapped)) = self.shown_in(group).map(|(d, v)| ((v.view.row_count(d.doc.model.rope()) as f32 - vis as f32 / 2.0).max(0.0), v.view.wrap().is_some())) else { return };
            if let Some((top, left)) = self.scroll_of(group) {
                *top = (*top + lines).clamp(0.0, max);
                *left = if wrapped { 0.0 } else { (*left + cols).max(0.0) };
            }
        }
        self.follow_scroll(group);
    }

    fn scroll_of(&mut self, group: usize) -> Option<(&mut f32, &mut f32)> {
        let live = group == self.groups.focused;
        let i = if live { self.active? } else { self.index_of(self.groups.list.get(group)?.active?)? };
        let d = self.docs.get_mut(i)?;
        Some(match d.doc.parked.as_mut().filter(|_| !live) {
            Some(p) => (&mut p.scroll_top, &mut p.scroll_left),
            None => (&mut d.scroll_top, &mut d.scroll_left),
        })
    }

    /// With synchronized scrolling, put the other group where `group` is.
    pub fn follow_scroll(&mut self, group: usize) {
        let Some(delta) = self.groups.sync.filter(|_| self.is_split()) else { return };
        let Some((top, left)) = self.scroll_of(group).map(|(t, l)| (*t, *l)) else { return };
        let wanted = if group == 0 { top - delta } else { top + delta };
        if let Some((t, l)) = self.scroll_of(1 - group) {
            (*t, *l) = (wanted.max(0.0), left);
        }
    }

    /// Turn synchronized scrolling on or off; lines that are next to each other now stay so.
    pub fn toggle_sync_scroll(&mut self) -> bool {
        if self.groups.sync.take().is_some() {
            return false;
        }
        self.split();
        let tops: Vec<f32> = (0..2).map(|g| self.scroll_of(g).map_or(0.0, |(t, _)| *t)).collect();
        self.groups.sync = Some(tops[0] - tops[1]);
        true
    }
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
