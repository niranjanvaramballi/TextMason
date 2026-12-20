//! Go to File (Ctrl+P): fuzzy matching over the folder's files (listed by `search:files`, which applies
//! `files.exclude` and .gitignore) plus the open documents.
use crate::editor::EditorModel;
use crate::workspace::fuzzy_score;

/// Rows shown at most; the list is cut after ranking.
pub const MAX_ITEMS: usize = 500;

#[derive(Default)]
pub struct QuickOpen {
    pub open: bool,
    pub query: EditorModel,
    pub root: Option<String>,
    /// Absolute paths: open documents first, then the folder's files.
    pub files: Vec<String>,
    /// Indices into `files`, best match first.
    pub items: Vec<usize>,
    pub selected: usize,
    pub loading: bool,
    pub truncated: bool,
}

/// Path relative to `root` for display and matching ('/' separated on every platform).
pub fn relative(root: Option<&str>, path: &str) -> String {
    let rel = root.and_then(|r| path.strip_prefix(r)).map_or(path, |p| p.trim_start_matches(['/', '\\']));
    rel.replace('\\', "/")
}

fn file_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

impl QuickOpen {
    /// Open the picker with the open documents; the folder listing arrives later through [`QuickOpen::set_files`].
    pub fn show(&mut self, root: Option<String>, open_docs: Vec<String>) {
        self.open = true;
        self.query = EditorModel::default();
        self.loading = root.is_some();
        self.root = root;
        self.files = open_docs;
        self.truncated = false;
        self.refilter();
    }

    pub fn close(&mut self) {
        self.open = false;
        self.loading = false;
    }

    pub fn set_files(&mut self, listed: Vec<String>, truncated: bool) {
        for f in listed {
            if !self.files.contains(&f) {
                self.files.push(f);
            }
        }
        self.loading = false;
        self.truncated = truncated;
        self.refilter();
    }

    pub fn rel(&self, i: usize) -> String {
        self.files.get(i).map(|f| relative(self.root.as_deref(), f)).unwrap_or_default()
    }

    /// Rank by the file name first (a match there is worth more), then by the whole relative path.
    pub fn refilter(&mut self) {
        let q = self.query.text();
        let mut scored: Vec<(i32, usize)> = self
            .files
            .iter()
            .enumerate()
            .filter_map(|(i, f)| {
                let rel = relative(self.root.as_deref(), f);
                let by_name = fuzzy_score(&q, file_name(&rel)).map(|s| s * 2);
                by_name.max(fuzzy_score(&q, &rel)).map(|s| (s, i))
            })
            .collect();
        if !q.is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        self.items = scored.into_iter().take(MAX_ITEMS).map(|(_, i)| i).collect();
        self.selected = 0;
    }

    pub fn move_selection(&mut self, down: bool) {
        let n = self.items.len().max(1);
        self.selected = if down { (self.selected + 1) % n } else { (self.selected + n - 1) % n };
    }

    pub fn chosen(&self) -> Option<String> {
        self.items.get(self.selected).and_then(|&i| self.files.get(i)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_on_every_platform() {
        assert_eq!(relative(Some("/r/p"), "/r/p/src/a.rs"), "src/a.rs");
        assert_eq!(relative(Some("C:\\p"), "C:\\p\\src\\a.rs"), "src/a.rs");
        assert_eq!(relative(None, "/x/y"), "/x/y");
        assert_eq!(relative(Some("/other"), "/x/y"), "/x/y");
        assert_eq!(file_name("a/b/c.rs"), "c.rs");
    }

    #[test]
    fn file_names_rank_above_folders_and_open_documents_come_first() {
        let mut q = QuickOpen::default();
        q.show(Some("/r".into()), vec!["/elsewhere/notes.md".into()]);
        assert!(q.loading && q.open);
        assert_eq!(q.items, vec![0]);
        q.set_files(vec!["/r/main/other.rs".into(), "/r/src/main.rs".into(), "/elsewhere/notes.md".into()], true);
        assert!(!q.loading && q.truncated);
        assert_eq!(q.files.len(), 3, "an open document listed again is not doubled");
        assert_eq!(q.items, vec![0, 1, 2], "no query keeps the listing order");
        q.query.type_text("main");
        q.refilter();
        assert_eq!(q.chosen().as_deref(), Some("/r/src/main.rs"));
        assert_eq!(q.rel(q.items[0]), "src/main.rs");
        q.move_selection(true);
        assert_eq!(q.chosen().as_deref(), Some("/r/main/other.rs"));
        q.move_selection(true);
        assert_eq!(q.selected, 0, "moving down wraps");
        q.move_selection(false);
        assert_eq!(q.selected, 1, "moving up wraps");
        q.query = EditorModel::new("zzz");
        q.refilter();
        assert_eq!(q.chosen(), None);
        q.move_selection(false);
        assert_eq!(q.rel(99), "");
        q.close();
        assert!(!q.open);
    }
}
