use super::*;
use crate::document::Document;
use crate::state::EditCmd;

fn state(names: &[&str]) -> State {
    let mut s = State::new(vec![]);
    for n in names {
        s.add(Document::open(n.into(), &"line\n".repeat(200), "utf8".into(), false, "LF"));
    }
    s
}
fn tabs(s: &State) -> Vec<Vec<String>> {
    s.groups.list.iter().map(|g| g.tabs.iter().map(|t| s.docs[s.index_of(*t).unwrap()].doc.title()).collect()).collect()
}
fn front(s: &State) -> String {
    s.doc().map_or(String::new(), |d| d.doc.title())
}

#[test]
fn tabs_open_after_the_active_one_and_close_to_a_neighbour() {
    let mut s = state(&["/a", "/b", "/c"]);
    s.activate(0);
    s.add(Document::open("/d".into(), "", "utf8".into(), false, "LF"));
    assert_eq!(tabs(&s), [["a", "d", "b", "c"]]);
    assert_eq!(front(&s), "d");
    s.cycle_tab(true);
    assert_eq!(front(&s), "b");
    s.cycle_tab(false);
    s.cycle_tab(false);
    s.cycle_tab(false);
    assert_eq!(front(&s), "c", "before the first is the last");
    let i = s.active.unwrap();
    s.close(i);
    assert_eq!(front(&s), "b");
    s.docs.clear();
    s.active = None;
    s.settle_groups();
    assert_eq!(s.groups.list, [Group::default()]);
}

#[test]
fn both_groups_edit_the_same_text_with_their_own_carets() {
    let mut s = state(&["/a", "/b"]);
    s.doc_mut().unwrap().doc.model.set_caret(10);
    s.doc_mut().unwrap().scroll_top = 5.0;
    s.split();
    assert_eq!((tabs(&s), s.groups.focused), (vec![vec!["a".into(), "b".into()], vec!["b".to_string()]], 1));
    assert_eq!(s.doc().unwrap().scroll_top, 5.0, "the new group starts at the same place");
    s.doc_mut().unwrap().doc.model.set_caret(0);
    s.type_text("ab\n");
    let caret = |s: &State, g: usize| s.shown_in(g).unwrap().1.primary.head;
    assert_eq!((caret(&s, 0), caret(&s, 1)), (13, 3), "the other caret stays with its text");
    s.focus_group(0);
    assert_eq!((s.doc().unwrap().doc.model.primary().head, caret(&s, 1)), (13, 3));
    s.edit(EditCmd::Undo);
    assert_eq!(caret(&s, 1), 0);
    s.split();
    assert_eq!(s.groups.list.len(), 2, "no third group");
    let id = s.doc().unwrap().id;
    assert!(s.remove_tab(id), "the document stays open in the other group");
    assert_eq!(tabs(&s), [["a"], ["b"]]);
    assert_eq!(front(&s), "a");
    assert!(!s.remove_tab(id));
    assert!(s.docs.iter().all(|d| d.doc.parked.is_none()));
}

#[test]
fn moving_joining_and_closing_the_last_tab() {
    let mut s = state(&["/a", "/b"]);
    s.move_to_other();
    assert_eq!(tabs(&s), [["a"], ["b"]]);
    assert_eq!((front(&s), s.groups.focused), ("b".into(), 1));
    s.activate(0);
    assert_eq!(s.groups.focused, 0, "a document opens in the group that has it");
    s.clone_to_other();
    assert_eq!(tabs(&s), [vec!["a"], vec!["b", "a"]]);
    s.focus_group(0);
    s.move_to_other();
    assert_eq!(tabs(&s), [vec![], vec!["b", "a"]]);
    assert_eq!(front(&s), "a");
    s.focus_group(0);
    assert!(s.doc().is_none());
    s.unsplit();
    assert_eq!((tabs(&s), s.is_split(), front(&s)), (vec![vec!["b".to_string(), "a".into()]], false, "a".into()));
    s.move_to_other();
    let i = s.active.unwrap();
    s.close(i);
    assert!(!s.is_split(), "the second group closes with its last tab");
    assert_eq!(front(&s), "b");
    assert_eq!(s.groups.recent.len(), 1);
}

#[test]
fn groups_scroll_together() {
    let mut s = state(&["/a"]);
    s.split();
    s.scroll_group(1, 20.0, 0.0);
    assert!(s.toggle_sync_scroll());
    let top = |s: &State, g: usize| s.shown_in(g).unwrap().1.scroll_top;
    s.scroll_group(0, 7.0, 0.0);
    assert_eq!((top(&s, 0), top(&s, 1)), (7.0, 27.0), "the distance is kept");
    s.scroll_group(1, 3.0, 2.0);
    assert_eq!((top(&s, 0), top(&s, 1), s.shown_in(0).unwrap().1.scroll_left), (10.0, 30.0, 2.0));
    assert!(!s.toggle_sync_scroll());
    s.scroll_group(0, 5.0, 0.0);
    assert_eq!(top(&s, 1), 30.0);
    s.set_other_viewport(10, 40);
    s.scroll_group(0, 9999.0, 0.0);
    assert!(top(&s, 0) > 100.0 && top(&s, 0) < 201.0);
}
