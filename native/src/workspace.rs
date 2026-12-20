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

    pub fn set_children(&mut self, dir: &str, entries: Vec<Entry>) {
        self.children.insert(dir.to_string(), entries);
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
