//! Folder walker for Find in Files and the Java indexer (port of `walk` in src/indexer/engine.mjs).
use crate::glob::{glob_to_regex, Gitignore};
use regex::Regex;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
pub struct WalkOptions {
    /// Folder and file names skipped anywhere in the tree.
    pub exclude: Vec<String>,
    pub use_gitignore: bool,
    pub include: Vec<String>,
    pub exclude_globs: Vec<String>,
    pub include_hidden: bool,
    /// Windows paths are case-insensitive, so globs are too.
    pub case_insensitive: bool,
}

struct Scoped {
    /// Path of the folder holding the .gitignore, relative to the walk root (`""` for the root itself).
    base: String,
    ig: Gitignore,
}

impl Scoped {
    fn ignored(&self, rel: &str, is_dir: bool) -> bool {
        if self.base.is_empty() {
            return self.ig.ignored(rel, is_dir);
        }
        match rel.strip_prefix(&self.base).and_then(|r| r.strip_prefix('/')) {
            Some(sub) => self.ig.ignored(sub, is_dir),
            None => false,
        }
    }
}

/// A folder still to read: its path, its path relative to the root, and the .gitignore files in force there.
type Pending = (PathBuf, String, Arc<Vec<Arc<Scoped>>>);

pub struct Walker {
    opts: WalkOptions,
    exclude_names: HashSet<String>,
    include: Vec<Regex>,
    exclude_globs: Vec<Regex>,
    stack: Vec<Pending>,
    pending: std::vec::IntoIter<PathBuf>,
}

impl Walker {
    /// Fails when a glob cannot be compiled, before any file is touched.
    pub fn new(root: &Path, opts: WalkOptions) -> Result<Walker, String> {
        let ci = opts.case_insensitive;
        let include = opts.include.iter().map(|g| glob_to_regex(g, ci)).collect::<Result<Vec<_>, _>>()?;
        let exclude_globs = opts.exclude_globs.iter().map(|g| glob_to_regex(g, ci)).collect::<Result<Vec<_>, _>>()?;
        Ok(Walker {
            exclude_names: opts.exclude.iter().cloned().collect(),
            stack: vec![(root.to_path_buf(), String::new(), Arc::new(Vec::new()))],
            opts,
            include,
            exclude_globs,
            pending: Vec::new().into_iter(),
        })
    }

    fn expand(&mut self) -> bool {
        let Some((dir, rel_dir, ignores)) = self.stack.pop() else { return false };
        let Ok(rd) = std::fs::read_dir(&dir) else { return true };
        let entries: Vec<_> = rd.filter_map(Result::ok).collect();
        let mut ignores = ignores;
        if self.opts.use_gitignore && entries.iter().any(|e| e.file_name() == ".gitignore") {
            if let Ok(text) = std::fs::read(dir.join(".gitignore")) {
                let scoped = Scoped { base: rel_dir.clone(), ig: Gitignore::parse(&String::from_utf8_lossy(&text), self.opts.case_insensitive) };
                let mut v = (*ignores).clone();
                v.push(Arc::new(scoped));
                ignores = Arc::new(v);
            }
        }
        let mut files = Vec::new();
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if self.exclude_names.contains(&name) {
                continue;
            }
            if !self.opts.include_hidden && name.starts_with('.') {
                continue;
            }
            let rel = if rel_dir.is_empty() { name.clone() } else { format!("{rel_dir}/{name}") };
            // `file_type` does not follow symlinks: links are neither searched nor descended into
            let Ok(ft) = e.file_type() else { continue };
            if ignores.iter().any(|ig| ig.ignored(&rel, ft.is_dir())) {
                continue;
            }
            if self.exclude_globs.iter().any(|r| r.is_match(&rel) || r.is_match(&name)) {
                continue;
            }
            if ft.is_dir() {
                self.stack.push((e.path(), rel, ignores.clone()));
            } else if ft.is_file() {
                if !self.include.is_empty() && !self.include.iter().any(|r| r.is_match(&rel) || r.is_match(&name)) {
                    continue;
                }
                files.push(e.path());
            }
        }
        self.pending = files.into_iter();
        true
    }
}

impl Iterator for Walker {
    type Item = PathBuf;
    fn next(&mut self) -> Option<PathBuf> {
        loop {
            if let Some(f) = self.pending.next() {
                return Some(f);
            }
            if !self.expand() {
                return None;
            }
        }
    }
}
