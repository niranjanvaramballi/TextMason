//! View-models for the workbench around the editor: the file tree, the tab strip and the command palette filter.
//! They hold no GPUI types, so their behaviour is unit-tested directly.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// `fs:list` answer (folders first, sorted by the service) to entries.
pub fn parse_list(v: &Value) -> Vec<Entry> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|e| Some(Entry { name: e["name"].as_str()?.to_string(), path: e["path"].as_str()?.to_string(), is_dir: e["isDir"].as_bool().unwrap_or(false) }))
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub depth: usize,
    pub entry: Entry,
    pub expanded: bool,
}

#[derive(Default)]
pub struct Explorer {
    pub root: Option<String>,
    children: HashMap<String, Vec<Entry>>,
    expanded: HashSet<String>,
    pub selected: Option<String>,
}

impl Explorer {
    pub fn set_root(&mut self, root: String, entries: Vec<Entry>) {
        self.children.clear();
        self.expanded.clear();
        self.selected = None;
        self.children.insert(root.clone(), entries);
        self.root = Some(root);
    }

    pub fn root_name(&self) -> Option<String> {
        let r = self.root.as_deref()?;
        let t = r.trim_end_matches(['/', '\\']);
        Some(t.rsplit(['/', '\\']).next().filter(|n| !n.is_empty()).unwrap_or(r).to_string())
    }

    /// Store a folder's listing; folders that are gone from it are forgotten with everything below them.
    pub fn set_children(&mut self, dir: &str, entries: Vec<Entry>) {
        let old = self.children.insert(dir.to_string(), entries).unwrap_or_default();
        let kept: HashSet<&str> = self.children[dir].iter().filter(|e| e.is_dir).map(|e| e.path.as_str()).collect();
        let gone: Vec<String> = old.into_iter().filter(|e| e.is_dir && !kept.contains(e.path.as_str())).map(|e| e.path).collect();
        gone.iter().for_each(|g| self.forget(g));
    }

    /// Drop what is known about a folder and its subfolders (deleted, or no longer readable).
    pub fn forget(&mut self, dir: &str) {
        self.children.retain(|k, _| !is_inside(k, dir));
        self.expanded.retain(|k| !is_inside(k, dir));
    }

    /// A folder or file moved: expanded folders and the selection move along.
    pub fn renamed(&mut self, from: &str, to: &str) {
        let moved = |k: &str| if is_inside(k, from) { format!("{to}{}", &k[from.len()..]) } else { k.to_string() };
        self.expanded = self.expanded.iter().map(|k| moved(k)).collect();
        self.selected = self.selected.as_deref().map(moved);
        // listings hold full paths of their entries, so they are read again instead of rewritten
        self.children.retain(|k, _| !is_inside(k, from));
    }

    /// The folders whose contents are on screen: the root and every expanded folder that can be seen.
    pub fn shown_dirs(&self) -> Vec<String> {
        let mut out: Vec<String> = self.root.iter().cloned().collect();
        out.extend(self.rows().into_iter().filter(|r| r.expanded).map(|r| r.entry.path));
        out
    }

    pub fn expand(&mut self, dir: &str) {
        if self.root.as_deref() != Some(dir) {
            self.expanded.insert(dir.to_string());
        }
    }

    pub fn collapse_all(&mut self) {
        self.expanded.clear();
    }

    pub fn selected_row(&self) -> Option<Row> {
        let sel = self.selected.as_deref()?;
        self.rows().into_iter().find(|r| r.entry.path == sel)
    }

    /// Where a new file or folder goes: the selected folder, the folder of the selected file, or the root.
    pub fn target_dir(&self) -> Option<String> {
        match self.selected_row() {
            Some(r) if r.entry.is_dir => Some(r.entry.path),
            Some(r) => Some(parent_of(&r.entry.path)?.to_string()),
            None => self.root.clone(),
        }
    }

    /// Up / Down in the tree; returns the new row index.
    pub fn move_selection(&mut self, down: bool) -> Option<usize> {
        let rows = self.rows();
        let last = rows.len().checked_sub(1)?;
        let now = self.selected.as_deref().and_then(|s| rows.iter().position(|r| r.entry.path == s));
        let next = match now {
            None => 0,
            Some(i) if down => (i + 1).min(last),
            Some(i) => i.saturating_sub(1),
        };
        self.selected = Some(rows[next].entry.path.clone());
        Some(next)
    }

    /// Expand or collapse a folder; returns true when its children still have to be listed.
    pub fn toggle(&mut self, dir: &str) -> bool {
        self.selected = Some(dir.to_string());
        if !self.expanded.remove(dir) {
            self.expanded.insert(dir.to_string());
            return !self.children.contains_key(dir);
        }
        false
    }

    pub fn is_expanded(&self, dir: &str) -> bool {
        self.expanded.contains(dir)
    }

    /// The visible tree, depth first.
    pub fn rows(&self) -> Vec<Row> {
        let mut out = vec![];
        if let Some(root) = &self.root {
            self.push_rows(root, 0, &mut out);
        }
        out
    }

    fn push_rows(&self, dir: &str, depth: usize, out: &mut Vec<Row>) {
        for e in self.children.get(dir).into_iter().flatten() {
            let expanded = e.is_dir && self.expanded.contains(&e.path);
            out.push(Row { depth, entry: e.clone(), expanded });
            if expanded {
                self.push_rows(&e.path, depth + 1, out);
            }
        }
    }
}

/// Keys in the tree that need the file service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplorerAct {
    /// Enter, or Right on a closed folder.
    Open,
    Trash,
}

/// `path` is `dir` or something below it.
pub fn is_inside(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|rest| rest.is_empty() || dir.ends_with(['/', '\\']) || rest.starts_with(['/', '\\']))
}

/// The folder part of a full path (`/a` is in `/`, `C:\a` in `C:\`).
pub fn parent_of(path: &str) -> Option<&str> {
    let i = path.rfind(['/', '\\'])?;
    let root = i == 0 || path[..i].ends_with(':');
    Some(&path[..if root { i + 1 } else { i }])
}

/// `path` as seen from `root`, for the clipboard.
pub fn relative<'a>(path: &'a str, root: &str) -> &'a str {
    if is_inside(path, root) { path[root.len()..].trim_start_matches(['/', '\\']) } else { path }
}

/// Which tab becomes active after closing tab `closed` (of `len`, before removal) while `active` was active.
pub fn active_after_close(len: usize, active: usize, closed: usize) -> Option<usize> {
    if len <= 1 {
        return None;
    }
    Some(if closed < active || (closed == active && active == len - 1) { active - 1 } else { active })
}

/// Fuzzy match: every query character must appear in order. Higher scores for consecutive runs and word starts.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.chars().collect();
    let (mut qi, mut score, mut prev) = (0, 0i32, None::<usize>);
    for (i, c) in t.iter().enumerate() {
        if qi < q.len() && c.to_lowercase().eq(std::iter::once(q[qi])) {
            let word_start = i == 0 || !t[i - 1].is_alphanumeric() || (t[i - 1].is_lowercase() && c.is_uppercase());
            score += 1 + if prev == Some(i.wrapping_sub(1)) { 5 } else { 0 } + if word_start { 3 } else { 0 };
            prev = Some(i);
            qi += 1;
        }
    }
    (qi == q.len()).then_some(score * 16 - t.len() as i32)
}

/// Indices of `titles` matching `query`, best first (stable for ties).
pub fn filter(titles: &[&str], query: &str) -> Vec<usize> {
    let mut scored: Vec<(i32, usize)> = titles.iter().enumerate().filter_map(|(i, t)| fuzzy_score(query, t).map(|s| (s, i))).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn e(name: &str, path: &str, is_dir: bool) -> Entry {
        Entry { name: name.into(), path: path.into(), is_dir }
    }

    #[test]
    fn list_answers_become_entries() {
        let v = json!([{"name": "src", "path": "/r/src", "isDir": true}, {"name": "a", "path": "/r/a"}, {"bad": 1}]);
        assert_eq!(parse_list(&v), vec![e("src", "/r/src", true), e("a", "/r/a", false)]);
        assert!(parse_list(&json!(null)).is_empty());
    }

    #[test]
    fn tree_expands_lazily_and_flattens_depth_first() {
        let mut x = Explorer::default();
        assert!(x.rows().is_empty() && x.root_name().is_none());
        x.set_root("/r/proj/".into(), vec![e("src", "/r/proj/src", true), e("main.rs", "/r/proj/main.rs", false)]);
        assert_eq!(x.root_name().as_deref(), Some("proj"));
        assert_eq!(x.rows().len(), 2);
        assert!(x.toggle("/r/proj/src"));
        assert!(x.is_expanded("/r/proj/src"));
        x.set_children("/r/proj/src", vec![e("lib.rs", "/r/proj/src/lib.rs", false)]);
        let rows = x.rows();
        assert_eq!(rows.iter().map(|r| (r.depth, r.entry.name.as_str(), r.expanded)).collect::<Vec<_>>(), vec![(0, "src", true), (1, "lib.rs", false), (0, "main.rs", false)]);
        assert!(!x.toggle("/r/proj/src"));
        assert_eq!(x.rows().len(), 2);
        assert!(!x.toggle("/r/proj/src"), "children are cached");
        assert_eq!(x.selected.as_deref(), Some("/r/proj/src"));
        x.set_root("/".into(), vec![]);
        assert_eq!(x.root_name().as_deref(), Some("/"));
        x.set_root("C:\\".into(), vec![]);
        assert_eq!(x.root_name().as_deref(), Some("C:"));
    }

    #[test]
    fn paths_below_a_folder() {
        assert!(is_inside("/r/a", "/r") && is_inside("/r", "/r") && is_inside("/a", "/") && is_inside("C:\\p\\x", "C:\\p"));
        assert!(!is_inside("/rest", "/r") && !is_inside("/", "/r"));
        assert_eq!((parent_of("/a/b"), parent_of("/a"), parent_of("C:\\a"), parent_of("C:\\a\\b"), parent_of("a")), (Some("/a"), Some("/"), Some("C:\\"), Some("C:\\a"), None));
        assert_eq!((relative("/r/a/b", "/r"), relative("/x", "/r"), relative("/x/y", "/")), ("a/b", "/x", "x/y"));
    }

    #[test]
    fn tree_follows_renames_deletes_and_the_keyboard() {
        let mut x = Explorer::default();
        assert_eq!((x.move_selection(true), x.target_dir()), (None, None));
        x.set_root("/r".into(), vec![e("a", "/r/a", true), e("f", "/r/f", false)]);
        assert_eq!(x.target_dir().as_deref(), Some("/r"));
        x.toggle("/r/a");
        x.set_children("/r/a", vec![e("b", "/r/a/b", true), e("g", "/r/a/g", false)]);
        x.expand("/r/a/b");
        x.set_children("/r/a/b", vec![]);
        assert_eq!(x.shown_dirs(), ["/r", "/r/a", "/r/a/b"]);
        assert_eq!(x.target_dir().as_deref(), Some("/r/a"));
        assert_eq!((x.move_selection(false), x.move_selection(true), x.move_selection(true)), (Some(0), Some(1), Some(2)));
        assert_eq!((x.selected.as_deref(), x.target_dir().as_deref()), (Some("/r/a/g"), Some("/r/a")));
        assert_eq!((x.move_selection(true), x.move_selection(true)), (Some(3), Some(3)));
        assert_eq!(x.target_dir().as_deref(), Some("/r"));

        x.selected = Some("/r/a/g".into());
        x.renamed("/r/a", "/r/z");
        assert_eq!(x.selected.as_deref(), Some("/r/z/g"));
        assert!(x.is_expanded("/r/z") && x.is_expanded("/r/z/b") && !x.is_expanded("/r/a"));
        x.set_children("/r", vec![e("z", "/r/z", true)]);
        x.set_children("/r/z", vec![e("b", "/r/z/b", true)]);
        assert_eq!(x.rows().len(), 2);
        x.set_children("/r", vec![e("f", "/r/f", false)]);
        assert!(!x.is_expanded("/r/z") && !x.is_expanded("/r/z/b"), "deleted folders are forgotten");
        x.expand("/r");
        assert!(!x.is_expanded("/r"), "the root is always open");
        x.toggle("/r/q");
        x.collapse_all();
        assert_eq!(x.shown_dirs(), ["/r"]);
    }

    #[test]
    fn closing_tabs_picks_a_neighbour() {
        assert_eq!(active_after_close(1, 0, 0), None);
        assert_eq!(active_after_close(3, 1, 1), Some(1));
        assert_eq!(active_after_close(3, 2, 2), Some(1));
        assert_eq!(active_after_close(3, 2, 0), Some(1));
        assert_eq!(active_after_close(3, 0, 2), Some(0));
    }

    #[test]
    fn fuzzy_filter_ranks_word_starts_and_runs() {
        assert_eq!(fuzzy_score("", "x"), Some(0));
        assert!(fuzzy_score("zz", "File: Save").is_none());
        let titles = ["File: Save As", "File: Save", "View: Toggle Theme", "Find: Replace"];
        assert_eq!(filter(&titles, "save")[0], 1);
        assert_eq!(filter(&titles, "tt"), vec![2]);
        assert_eq!(filter(&titles, "fr"), vec![3]);
        assert_eq!(filter(&titles, "").len(), 4);
        assert!(fuzzy_score("ts", "toggleSidebar").unwrap() > fuzzy_score("ts", "tests").unwrap());
    }
}
