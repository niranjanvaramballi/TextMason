//! Syntax highlighting with tree-sitter. Each language pairs an MIT-licensed grammar crate with the highlight query
//! it ships; capture names are folded into a small set of [`Token`]s that the themes colour. Parsing is incremental
//! (the editor model reports byte edits) and highlighting only queries the visible lines.
use crate::editor::ByteEdit;
use ropey::Rope;
use std::ops::Range;
use std::sync::OnceLock;
use streaming_iterator::StreamingIterator;
use tree_sitter::{InputEdit, Parser, Point, Query, QueryCursor, Tree};

/// Files above this size are shown without highlighting so opening a huge log never stalls on parsing.
pub const MAX_PARSE_BYTES: usize = 8 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    Rust,
    JavaScript,
    TypeScript,
    Tsx,
    Python,
    Json,
    Markdown,
    Java,
    PlainText,
}

impl Language {
    pub const ALL: [Language; 9] = [Self::PlainText, Self::Rust, Self::JavaScript, Self::TypeScript, Self::Tsx, Self::Python, Self::Json, Self::Markdown, Self::Java];

    pub fn from_path(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
        let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        match ext {
            "rs" => Self::Rust,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "py" | "pyw" | "pyi" => Self::Python,
            "json" | "jsonc" | "code-workspace" => Self::Json,
            "md" | "markdown" | "mdx" => Self::Markdown,
            "java" => Self::Java,
            _ if name == ".babelrc" || name == ".eslintrc" => Self::Json,
            _ => Self::PlainText,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TypeScript JSX",
            Self::Python => "Python",
            Self::Json => "JSON",
            Self::Markdown => "Markdown",
            Self::Java => "Java",
            Self::PlainText => "Plain Text",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Keyword,
    String,
    Escape,
    Comment,
    Function,
    Type,
    Number,
    Constant,
    Property,
    Operator,
    Punctuation,
    Tag,
    Attribute,
    Heading,
    Link,
}

/// Fold a tree-sitter capture name (`keyword.control`, `string.special`, `text.title` ...) into a token.
pub fn token_for_capture(name: &str) -> Option<Token> {
    let head = name.split('.').next().unwrap_or(name);
    Some(match (head, name) {
        (_, "string.escape" | "escape") => Token::Escape,
        (_, "variable.builtin" | "constant.builtin") => Token::Constant,
        (_, "text.title" | "markup.heading") => Token::Heading,
        (_, "text.uri" | "text.reference" | "markup.link") => Token::Link,
        (_, "text.literal" | "markup.raw") => Token::String,
        ("keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass", _) => Token::Keyword,
        ("string" | "character", _) => Token::String,
        ("comment", _) => Token::Comment,
        ("function" | "method" | "constructor", _) => Token::Function,
        ("type" | "class" | "interface" | "enum" | "struct" | "namespace" | "module", _) => Token::Type,
        ("number" | "float" | "boolean", _) => Token::Number,
        ("constant", _) => Token::Constant,
        ("property" | "field" | "label", _) => Token::Property,
        ("attribute", _) => Token::Attribute,
        ("operator", _) => Token::Operator,
        ("punctuation", _) => Token::Punctuation,
        ("tag", _) => Token::Tag,
        _ => return None,
    })
}

struct Config {
    language: tree_sitter::Language,
    query: Query,
    tokens: Vec<Option<Token>>,
}

fn build(language: tree_sitter::Language, queries: &[&str]) -> Option<Config> {
    let query = Query::new(&language, &queries.concat()).ok()?;
    let tokens = query.capture_names().iter().map(|n| token_for_capture(n)).collect();
    Some(Config { language, query, tokens })
}

fn config(lang: Language) -> Option<&'static Config> {
    macro_rules! cached {
        ($lang:expr, $queries:expr) => {{
            static C: OnceLock<Option<Config>> = OnceLock::new();
            C.get_or_init(|| build($lang.into(), $queries)).as_ref()
        }};
    }
    use tree_sitter_javascript as js;
    use tree_sitter_typescript as ts;
    match lang {
        Language::Rust => cached!(tree_sitter_rust::LANGUAGE, &[tree_sitter_rust::HIGHLIGHTS_QUERY]),
        Language::JavaScript => cached!(js::LANGUAGE, &[js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY]),
        Language::TypeScript => cached!(ts::LANGUAGE_TYPESCRIPT, &[ts::HIGHLIGHTS_QUERY, js::HIGHLIGHT_QUERY]),
        Language::Tsx => cached!(ts::LANGUAGE_TSX, &[ts::HIGHLIGHTS_QUERY, js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY]),
        Language::Python => cached!(tree_sitter_python::LANGUAGE, &[tree_sitter_python::HIGHLIGHTS_QUERY]),
        Language::Json => cached!(tree_sitter_json::LANGUAGE, &[tree_sitter_json::HIGHLIGHTS_QUERY]),
        Language::Markdown => cached!(tree_sitter_md::LANGUAGE, &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK]),
        Language::Java => cached!(tree_sitter_java::LANGUAGE, &[tree_sitter_java::HIGHLIGHTS_QUERY]),
        Language::PlainText => None,
    }
}

/// One highlighted run inside a line: byte range relative to the line start.
pub type Span = (Range<usize>, Token);

pub struct Syntax {
    config: &'static Config,
    parser: Parser,
    tree: Option<Tree>,
}

impl Syntax {
    /// `None` for plain text or a grammar that fails to load.
    pub fn new(lang: Language) -> Option<Self> {
        let config = config(lang)?;
        let mut parser = Parser::new();
        parser.set_language(&config.language).ok()?;
        Some(Self { config, parser, tree: None })
    }

    pub fn has_tree(&self) -> bool {
        self.tree.is_some()
    }

    /// Parse from scratch (or incrementally after [`Syntax::edit`]).
    pub fn parse(&mut self, rope: &Rope) {
        if rope.len_bytes() > MAX_PARSE_BYTES {
            self.tree = None;
            return;
        }
        let mut read = |byte: usize, _: Point| -> &[u8] {
            if byte >= rope.len_bytes() {
                return &[];
            }
            let (chunk, start, _, _) = rope.chunk_at_byte(byte);
            &chunk.as_bytes()[byte - start..]
        };
        self.tree = self.parser.parse_with_options(&mut read, self.tree.as_ref(), None);
    }

    /// Apply the model's edits to the old tree and re-parse only what changed.
    pub fn edit(&mut self, edits: &[ByteEdit], rope: &Rope) {
        if edits.is_empty() {
            return;
        }
        if let Some(tree) = self.tree.as_mut() {
            for e in edits {
                tree.edit(&InputEdit {
                    start_byte: e.start_byte,
                    old_end_byte: e.old_end_byte,
                    new_end_byte: e.new_end_byte,
                    start_position: Point::new(e.start.0, e.start.1),
                    old_end_position: Point::new(e.old_end.0, e.old_end.1),
                    new_end_position: Point::new(e.new_end.0, e.new_end.1),
                });
            }
        }
        self.parse(rope);
    }

    /// Highlight spans for each line in `lines`; inner nodes win over the nodes around them.
    pub fn highlight_lines(&self, rope: &Rope, lines: Range<usize>) -> Vec<Vec<Span>> {
        let end_line = lines.end.min(rope.len_lines());
        let first = lines.start.min(end_line);
        let n = end_line - first;
        let Some(tree) = self.tree.as_ref() else { return vec![vec![]; n] };
        let base = rope.line_to_byte(first);
        let end = if end_line >= rope.len_lines() { rope.len_bytes() } else { rope.line_to_byte(end_line) };
        let line_starts: Vec<usize> = (first..end_line).map(|l| rope.line_to_byte(l) - base).collect();
        let paint = self.paint(tree, rope, base..end);
        (0..n)
            .map(|i| {
                let a = line_starts[i];
                let b = line_starts.get(i + 1).copied().unwrap_or(paint.len());
                runs(&paint[a..b])
            })
            .collect()
    }

    /// Highlight spans of a piece of text, relative to its start. Used for parts of very long lines.
    pub fn highlight_bytes(&self, rope: &Rope, bytes: Range<usize>) -> Vec<Span> {
        self.tree.as_ref().map(|t| runs(&self.paint(t, rope, bytes))).unwrap_or_default()
    }

    /// Per byte: the token and the length of the node that set it; inner nodes win over the nodes around them.
    fn paint(&self, tree: &Tree, rope: &Rope, bytes: Range<usize>) -> Vec<Option<(Token, usize)>> {
        let (base, end) = (bytes.start, bytes.end.min(rope.len_bytes()).max(bytes.start));
        let mut paint: Vec<Option<(Token, usize)>> = vec![None; end - base];
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(base..end);
        let text = |node: tree_sitter::Node| rope.byte_slice(node.byte_range()).chunks().map(str::as_bytes);
        let mut captures = cursor.captures(&self.config.query, tree.root_node(), text);
        while let Some((m, i)) = captures.next() {
            let cap = m.captures()[*i];
            let Some(tok) = self.config.tokens[cap.index as usize] else { continue };
            let r = cap.node.byte_range();
            let len = r.len();
            for slot in &mut paint[r.start.clamp(base, end) - base..r.end.clamp(base, end) - base] {
                if slot.is_none_or(|(_, l)| len < l) {
                    *slot = Some((tok, len));
                }
            }
        }
        paint
    }

    /// Is this byte in a code block of a Markdown text?
    pub fn in_code_block(&self, byte: usize) -> bool {
        let node = self.tree.as_ref().and_then(|t| t.root_node().descendant_for_byte_range(byte, byte + 1));
        std::iter::successors(node, |n| n.parent()).any(|n| matches!(n.kind(), "fenced_code_block" | "indented_code_block"))
    }

    /// Is this byte inside a string or a comment, where brackets are only text?
    pub fn is_literal(&self, byte: usize) -> bool {
        let Some(node) = self.tree.as_ref().and_then(|t| t.root_node().descendant_for_byte_range(byte, byte + 1)) else { return false };
        let kind = node.kind();
        ["string", "comment", "char", "template", "regex"].iter().any(|k| kind.contains(k)) && node.child_count() == 0 || kind.contains("comment")
    }
}

fn runs(paint: &[Option<(Token, usize)>]) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    for (i, p) in paint.iter().enumerate() {
        let Some((tok, _)) = p else { continue };
        match out.last_mut() {
            Some((r, t)) if r.end == i && t == tok => r.end = i + 1,
            _ => out.push((i..i + 1, *tok)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorModel;

    fn tokens(lang: Language, src: &str) -> Vec<(String, Token)> {
        let rope = Rope::from_str(src);
        let mut s = Syntax::new(lang).expect("grammar loads");
        s.parse(&rope);
        let lines = s.highlight_lines(&rope, 0..rope.len_lines());
        lines
            .iter()
            .enumerate()
            .flat_map(|(l, spans)| {
                let line = rope.line(l).to_string();
                spans.iter().map(move |(r, t)| (line[r.clone()].to_string(), *t)).collect::<Vec<_>>()
            })
            .collect()
    }

    fn has(v: &[(String, Token)], text: &str, tok: Token) -> bool {
        v.iter().any(|(s, t)| s == text && *t == tok)
    }

    #[test]
    fn languages_from_paths() {
        assert_eq!(Language::from_path("/a/b/main.RS"), Language::Rust);
        assert_eq!(Language::from_path("C:\\x\\app.mjs"), Language::JavaScript);
        assert_eq!(Language::from_path("a.tsx"), Language::Tsx);
        assert_eq!(Language::from_path("a.d.ts"), Language::TypeScript);
        assert_eq!(Language::from_path("x.pyi"), Language::Python);
        assert_eq!(Language::from_path("tsconfig.json"), Language::Json);
        assert_eq!(Language::from_path(".eslintrc"), Language::Json);
        assert_eq!(Language::from_path("README.md"), Language::Markdown);
        assert_eq!(Language::from_path("A.java"), Language::Java);
        assert_eq!(Language::from_path("Makefile"), Language::PlainText);
        for l in Language::ALL {
            assert!(!l.name().is_empty());
        }
    }

    #[test]
    fn capture_names_fold_into_tokens() {
        assert_eq!(token_for_capture("keyword.control.return"), Some(Token::Keyword));
        assert_eq!(token_for_capture("string.escape"), Some(Token::Escape));
        assert_eq!(token_for_capture("string.special"), Some(Token::String));
        assert_eq!(token_for_capture("function.method"), Some(Token::Function));
        assert_eq!(token_for_capture("variable.builtin"), Some(Token::Constant));
        assert_eq!(token_for_capture("text.title"), Some(Token::Heading));
        assert_eq!(token_for_capture("text.uri"), Some(Token::Link));
        assert_eq!(token_for_capture("text.literal"), Some(Token::String));
        assert_eq!(token_for_capture("variable"), None);
        assert_eq!(token_for_capture("embedded"), None);
    }

    #[test]
    fn every_grammar_and_query_loads() {
        for l in Language::ALL {
            assert_eq!(Syntax::new(l).is_some(), l != Language::PlainText, "{l:?}");
        }
    }

    #[test]
    fn rust_tokens() {
        let v = tokens(Language::Rust, "// hi\nfn main() { let s = \"x\\n\"; 42 }\n");
        assert!(has(&v, "// hi", Token::Comment), "{v:?}");
        assert!(has(&v, "fn", Token::Keyword));
        assert!(has(&v, "main", Token::Function));
        assert!(has(&v, "\\n", Token::Escape), "{v:?}");
        assert!(has(&v, "42", Token::Constant) || has(&v, "42", Token::Number), "{v:?}");
    }

    #[test]
    fn other_languages_tokens() {
        let v = tokens(Language::JavaScript, "const a = 'q'; // c\n");
        assert!(has(&v, "const", Token::Keyword) && has(&v, "'q'", Token::String) && has(&v, "// c", Token::Comment), "{v:?}");
        let v = tokens(Language::TypeScript, "interface A { b: string }\n");
        assert!(has(&v, "interface", Token::Keyword), "{v:?}");
        let v = tokens(Language::Tsx, "const x = <div>hi</div>;\n");
        assert!(has(&v, "const", Token::Keyword), "{v:?}");
        let v = tokens(Language::Python, "def f():\n    return None  # z\n");
        assert!(has(&v, "def", Token::Keyword) && has(&v, "# z", Token::Comment), "{v:?}");
        let v = tokens(Language::Json, "{\"k\": 1, \"t\": true}\n");
        assert!(has(&v, "1", Token::Number), "{v:?}");
        let v = tokens(Language::Markdown, "# Title\n\n```\ncode\n```\n");
        assert!(v.iter().any(|(s, t)| s.contains("Title") && *t == Token::Heading), "{v:?}");
        let v = tokens(Language::Java, "class A { void m() { return; } }\n");
        assert!(has(&v, "class", Token::Keyword) && has(&v, "return", Token::Keyword), "{v:?}");
    }

    #[test]
    fn incremental_edits_keep_highlighting_in_step() {
        let mut model = EditorModel::new("fn a() {}\n");
        let mut s = Syntax::new(Language::Rust).unwrap();
        s.parse(model.rope());
        model.set_caret(0);
        model.type_text("// ");
        s.edit(&model.take_byte_edits(), model.rope());
        let spans = s.highlight_lines(model.rope(), 0..1);
        assert_eq!(spans[0], vec![(0..12, Token::Comment)]);
        model.undo();
        s.edit(&model.take_byte_edits(), model.rope());
        let spans = s.highlight_lines(model.rope(), 0..1);
        assert!(spans[0].iter().any(|(r, t)| *r == (0..2) && *t == Token::Keyword), "{spans:?}");
        s.edit(&[], model.rope());
    }

    #[test]
    fn visible_window_and_limits() {
        let src = "fn a() {}\n".repeat(50);
        let rope = Rope::from_str(&src);
        let mut s = Syntax::new(Language::Rust).unwrap();
        assert_eq!(s.highlight_lines(&rope, 0..3), vec![vec![]; 3]);
        s.parse(&rope);
        assert!(s.has_tree());
        let spans = s.highlight_lines(&rope, 40..45);
        assert_eq!(spans.len(), 5);
        assert!(spans.iter().all(|l| l.iter().any(|(r, t)| *r == (0..2) && *t == Token::Keyword)));
        assert_eq!(s.highlight_lines(&rope, 49..999).len(), 2);
        let big = Rope::from_str(&"x".repeat(MAX_PARSE_BYTES + 1));
        s.parse(&big);
        assert!(!s.has_tree());
    }
}
