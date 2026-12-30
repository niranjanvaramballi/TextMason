//! Language modes: which one a file gets, and how it is highlighted. A few languages have a tree-sitter grammar
//! ([`crate::syntax`]); the others are described by their keywords, comments and strings ([`crate::udl`]).
use crate::syntax::Language;
use crate::udl::{Kind, Udl};
use crate::syntax::Token;
use regex::Regex;
use std::sync::{Arc, OnceLock};

/// (words, what they are) in a compact form for the table below.
struct Words {
    keywords: &'static str,
    types: &'static str,
    constants: &'static str,
}

struct Info {
    id: &'static str,
    name: &'static str,
    /// Extensions and whole file names, in lower case.
    ext: &'static str,
    names: &'static str,
    grammar: Option<Language>,
    kind: Kind,
    line: &'static str,
    block: &'static str,
    strings: &'static str,
    ignore_case: bool,
    words: Words,
}

const NONE: Words = Words { keywords: "", types: "", constants: "" };
const PLAIN: Info = Info { id: "plaintext", name: "Plain Text", ext: "txt log text", names: "", grammar: Some(Language::PlainText), kind: Kind::Code, line: "", block: "", strings: "", ignore_case: false, words: NONE };

const fn grammar(id: &'static str, name: &'static str, ext: &'static str, language: Language, line: &'static str, block: &'static str) -> Info {
    Info { id, name, ext, grammar: Some(language), line, block, ..PLAIN }
}
const fn words(keywords: &'static str, types: &'static str, constants: &'static str) -> Words {
    Words { keywords, types, constants }
}

const C_LIKE: Info = Info { grammar: None, line: "//", block: "/* */", strings: "\" '", ..PLAIN };
const HASH: Info = Info { line: "#", block: "", ..C_LIKE };
const MARKUP: Info = Info { grammar: None, kind: Kind::Markup, block: "<!-- -->", ..PLAIN };

const TABLE: &[Info] = &[
    PLAIN,
    grammar("rust", "Rust", "rs", Language::Rust, "//", "/* */"),
    Info { names: "jakefile", ..grammar("javascript", "JavaScript", "js mjs cjs jsx es6", Language::JavaScript, "//", "/* */") },
    grammar("typescript", "TypeScript", "ts mts cts", Language::TypeScript, "//", "/* */"),
    grammar("typescriptreact", "TypeScript JSX", "tsx", Language::Tsx, "//", "/* */"),
    grammar("python", "Python", "py pyw pyi rpy cpy gyp gypi", Language::Python, "#", "\"\"\" \"\"\""),
    Info { names: ".babelrc .eslintrc .jshintrc", ..grammar("json", "JSON", "json jsonc bowerrc jscsrc webmanifest code-workspace har arb", Language::Json, "//", "/* */") },
    grammar("markdown", "Markdown", "md markdown mdown mkdn mkd mdwn mdtxt mdtext mdx", Language::Markdown, "", "<!-- -->"),
    Info { names: "jenkinsfile", ..grammar("java", "Java", "java jav gradle", Language::Java, "//", "/* */") },
    Info {
        id: "c",
        name: "C",
        ext: "c",
        words: words("break case continue default do else enum extern for goto if inline register return sizeof static struct switch typedef union volatile while const #include #define #undef #ifdef #ifndef #if #else #elif #endif #pragma", "auto char double float int long short signed unsigned void size_t bool", "NULL true false"),
        ..C_LIKE
    },
    Info {
        id: "cpp",
        name: "C++",
        ext: "cpp cc cxx hpp hh hxx h mm",
        words: words("alignas alignof asm break case catch class concept const consteval constexpr constinit const_cast continue co_await co_return co_yield decltype default delete do dynamic_cast else enum explicit export extern final for friend goto if inline mutable namespace new noexcept operator override private protected public register reinterpret_cast requires return sizeof static static_assert static_cast struct switch template this throw try typedef typeid typename union using virtual volatile while", "auto bool char char8_t char16_t char32_t double float int long short signed unsigned void wchar_t size_t", "nullptr NULL true false"),
        ..C_LIKE
    },
    Info {
        id: "csharp",
        name: "C#",
        ext: "cs csx cake",
        words: words("abstract as async await base break case catch checked class const continue default delegate do else enum event explicit extern finally fixed for foreach get goto if implicit in init interface internal is lock namespace new operator out override params partial private protected public readonly record ref return sealed set sizeof stackalloc static struct switch this throw try typeof unchecked unsafe using value virtual volatile when where while yield", "bool byte char decimal double dynamic float int long object sbyte short string uint ulong ushort var void", "true false null"),
        ..C_LIKE
    },
    Info {
        id: "go",
        name: "Go",
        ext: "go",
        strings: "\" ' `",
        words: words("break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var", "any bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr", "true false nil iota"),
        ..C_LIKE
    },
    Info {
        id: "php",
        name: "PHP",
        ext: "php php4 php5 phtml ctp",
        words: words("abstract and as break callable case catch class clone const continue declare default do echo else elseif empty enddeclare endfor endforeach endif endswitch endwhile enum extends final finally fn for foreach function global goto if implements include include_once instanceof insteadof interface isset list match namespace new or print private protected public readonly require require_once return static switch throw trait try unset use var while xor yield", "array bool float int iterable mixed object string void", "true false null TRUE FALSE NULL"),
        ..C_LIKE
    },
    Info {
        id: "ruby",
        name: "Ruby",
        ext: "rb rbx rjs gemspec pp",
        names: "rakefile gemfile podfile",
        block: "=begin =end",
        words: words("alias and begin break case class def defined? do else elsif end ensure for if in module next not or redo rescue retry return self super then undef unless until when while yield require require_relative attr_accessor attr_reader attr_writer private protected public", "", "true false nil"),
        ..HASH
    },
    Info {
        id: "kotlin",
        name: "Kotlin",
        ext: "kt kts",
        words: words("abstract actual annotation as break by catch class companion const constructor continue crossinline data do else enum expect external final finally for fun if import in infix init inline inner interface internal is lateinit noinline object open operator out override package private protected public reified return sealed super suspend tailrec this throw try typealias val var vararg when where while", "Any Array Boolean Byte Char Double Float Int List Long Map Nothing Set Short String Unit", "true false null"),
        ..C_LIKE
    },
    Info {
        id: "swift",
        name: "Swift",
        ext: "swift",
        strings: "\"",
        words: words("actor associatedtype async await break case catch class continue convenience default defer deinit do dynamic else enum extension fallthrough fileprivate final for func get guard if import in indirect infix init inout internal is lazy let mutating nonmutating open operator optional override postfix prefix private protocol public repeat required rethrows return self Self set some static struct subscript super switch throw throws try typealias unowned var weak where while", "Any Array Bool Character Dictionary Double Float Int Int64 Set String UInt Void", "true false nil"),
        ..C_LIKE
    },
    Info {
        id: "dart",
        name: "Dart",
        ext: "dart",
        words: words("abstract as assert async await break case catch class const continue covariant default deferred do else enum export extends extension external factory final finally for get hide if implements import in interface is late library mixin new on operator part required rethrow return sealed set show static super switch sync this throw try typedef var when while with yield", "bool double dynamic Function Future int Iterable List Map num Object Set Stream String void", "true false null"),
        ..C_LIKE
    },
    Info {
        id: "scala",
        name: "Scala",
        ext: "scala sc sbt",
        words: words("abstract case catch class def do else enum extends final finally for given if implicit import lazy match new object override package private protected return sealed super then this throw trait try type using val var while with yield", "Any Array Boolean Byte Char Double Float Int List Long Map Nothing Option Seq Set Short String Unit", "true false null None Some"),
        ..C_LIKE
    },
    Info {
        id: "objective-c",
        name: "Objective-C",
        ext: "m",
        words: words("@interface @implementation @end @property @protocol @class @selector break case const continue default do else enum extern for goto if in return self sizeof static struct super switch typedef union volatile while", "BOOL char double float id int long NSInteger NSString NSUInteger short signed unsigned void", "nil NULL YES NO true false"),
        ..C_LIKE
    },
    Info {
        id: "sql",
        name: "SQL",
        ext: "sql ddl dml",
        line: "--",
        ignore_case: true,
        words: words("add all alter and as asc begin between by cascade case check column commit constraint create cross cursor database declare default delete desc distinct drop else end except exec exists fetch foreign from full function grant group having if in index inner insert intersect into is join key left like limit merge not of offset on or order outer over partition primary procedure references replace returning revoke right rollback schema select set table then to top transaction trigger truncate union unique update use using values view when where while with", "bigint binary bit blob boolean char date datetime decimal double float int integer interval json money nchar numeric nvarchar real serial smallint text time timestamp tinyint uuid varbinary varchar", "null true false"),
        ..C_LIKE
    },
    Info {
        id: "shell",
        name: "Shell",
        ext: "sh bash zsh ksh fish gitignore",
        names: "makefile .bashrc .zshrc .profile .bash_profile cmakelists.txt .gitignore .dockerignore",
        words: words("alias break case cd continue do done echo elif else esac eval exec exit export fi for function if in local read readonly return select set shift source then trap unset until while", "", "true false"),
        ..HASH
    },
    Info {
        id: "powershell",
        name: "PowerShell",
        ext: "ps1 psm1 psd1",
        block: "<# #>",
        ignore_case: true,
        words: words("begin break catch class continue data do dynamicparam else elseif end enum exit filter finally for foreach from function if in param process return switch throw trap try until using while", "", "$true $false $null"),
        ..HASH
    },
    Info {
        id: "bat",
        name: "Batch",
        ext: "bat cmd",
        line: "rem ",
        block: "",
        strings: "\"",
        ignore_case: true,
        words: words("call cd choice cls copy del do echo else endlocal errorlevel exist exit for goto if in md mkdir move not pause popd pushd rd ren rmdir set setlocal shift start title type", "", "on off"),
        ..C_LIKE
    },
    Info { id: "css", name: "CSS", ext: "css", line: "", words: words("important @media @import @font-face @keyframes @supports", "", "auto inherit initial none unset"), ..C_LIKE },
    Info { id: "scss", name: "SCSS", ext: "scss", words: words("@include @mixin @extend @if @else @for @each @while @function @return @use @forward @media @import", "", "auto inherit initial none unset true false null"), ..C_LIKE },
    Info { id: "less", name: "Less", ext: "less", words: words("@media @import when and not", "", "auto inherit initial none unset true false"), ..C_LIKE },
    Info { id: "ini", name: "Ini", ext: "ini properties toml env cfg conf editorconfig", names: "config .gitconfig .editorconfig .env", words: words("", "", "true false yes no on off"), ..HASH },
    Info { id: "yaml", name: "YAML", ext: "yaml yml", names: "pubspec.lock", words: words("", "", "true false null yes no on off"), ..HASH },
    Info { id: "xml", name: "XML", ext: "xml xsd xsl xslt dtd ascx csproj config props targets wxi wxl wxs xaml svg svgz opf plist storyboard xib entitlements pom iml", ..MARKUP },
    Info { id: "html", name: "HTML", ext: "html htm shtml xhtml mdoc jsp asp aspx jshtm vue", ..MARKUP },
    Info {
        id: "lua",
        name: "Lua",
        ext: "lua",
        line: "--",
        block: "--[[ ]]",
        words: words("and break do else elseif end for function goto if in local not or repeat return then until while", "", "true false nil"),
        ..C_LIKE
    },
    Info {
        id: "perl",
        name: "Perl",
        ext: "pl pm",
        words: words("and bless chomp cmp continue defined delete die do each else elsif eq exists for foreach ge gt if join keys last le local lt map my ne next no not or our package pop print push redo ref require return shift sort split sub undef unless until use values wantarray while", "", ""),
        ..HASH
    },
    Info { id: "r", name: "R", ext: "r rhistory rprofile rt", words: words("break else for function if in next repeat return while library require", "", "TRUE FALSE NULL NA NaN Inf"), ..HASH },
    Info {
        id: "dockerfile",
        name: "Dockerfile",
        ext: "dockerfile",
        names: "dockerfile containerfile",
        ignore_case: true,
        words: words("add arg cmd copy entrypoint env expose from healthcheck label maintainer onbuild run shell stopsignal user volume workdir as", "", ""),
        ..HASH
    },
];

/// A language to choose from.
#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub id: String,
    pub name: String,
    pub grammar: Language,
    /// How to highlight it when there is no grammar.
    pub custom: Option<Custom>,
}

/// Compared by identity: definitions are never changed once loaded.
#[derive(Clone, Debug)]
pub struct Custom(pub Arc<Udl>);
impl PartialEq for Custom {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

fn split(s: &str) -> impl Iterator<Item = &str> {
    s.split(' ').filter(|w| !w.is_empty())
}

fn describe(i: &Info) -> Udl {
    let mut w = std::collections::HashMap::new();
    for (list, token) in [(i.words.keywords, Token::Keyword), (i.words.types, Token::Type), (i.words.constants, Token::Constant)] {
        w.extend(split(list).map(|x| (x.to_string(), token)));
    }
    Udl {
        id: i.id.into(),
        name: i.name.into(),
        extensions: vec![],
        first_line: None,
        kind: i.kind,
        ignore_case: i.ignore_case,
        words: w,
        operators: ["=>", "==", "!=", "<=", ">=", "&&", "||", "->", "::", "=", "+", "-", "*", "/", "%", "<", ">", "!", "&", "|", "^", "~", "?", ":"].map(String::from).to_vec(),
        line_comment: Some(i.line).filter(|l| !l.is_empty()).map(String::from),
        block_comment: i.block.split_once(' ').map(|(a, b)| (a.into(), b.into())),
        strings: split(i.strings).map(String::from).collect(),
        escape: Some('\\'),
        hex_prefix: Some("0x".into()),
        hex_suffix: None,
        bin_prefix: Some("0b".into()),
        suffixes: vec![],
        folding: vec![],
        monarch: None,
    }
}

/// All built-in languages, by name.
pub fn built_in() -> &'static [Mode] {
    static MODES: OnceLock<Vec<Mode>> = OnceLock::new();
    MODES.get_or_init(|| {
        let mut out: Vec<Mode> = TABLE.iter().map(|i| Mode { id: i.id.into(), name: i.name.into(), grammar: i.grammar.unwrap_or(Language::PlainText), custom: i.grammar.is_none().then(|| Custom(Arc::new(describe(i)))) }).collect();
        out.sort_by_key(|m| m.name.to_lowercase());
        out
    })
}

pub fn by_id(id: &str) -> Option<&'static Mode> {
    built_in().iter().find(|m| m.id == id)
}

pub fn plain_text() -> Mode {
    by_id(PLAIN.id).cloned().unwrap_or(Mode { id: PLAIN.id.into(), name: PLAIN.name.into(), grammar: Language::PlainText, custom: None })
}

pub fn of_udl(u: &Arc<Udl>) -> Mode {
    Mode { id: u.id.clone(), name: u.name.clone(), grammar: Language::PlainText, custom: Some(Custom(u.clone())) }
}

/// Some of the extensions, for the list to choose from.
pub fn extensions(id: &str) -> String {
    TABLE.iter().find(|i| i.id == id).map_or(String::new(), |i| split(i.ext).take(4).map(|e| format!(".{e}")).collect::<Vec<_>>().join(" "))
}

/// (line comment, block comment) of a mode.
pub fn comments(m: &Mode) -> (Option<String>, Option<(String, String)>) {
    if let Some(u) = &m.custom {
        return (u.0.line_comment.as_ref().map(|c| c.trim_end().to_string()), u.0.block_comment.clone());
    }
    let info = TABLE.iter().find(|i| i.id == m.id).unwrap_or(&PLAIN);
    let u = describe(info);
    (u.line_comment, u.block_comment)
}

fn by_first_line(line: &str) -> Option<&'static Mode> {
    static RULES: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            (r"^#!.*\bpython", "python"),
            (r"^#!.*\b(bash|sh|zsh)\b", "shell"),
            (r"^#!.*\bnode\b", "javascript"),
            (r"^#!.*\bperl\b", "perl"),
            (r"^#!.*\bruby\b", "ruby"),
            (r"^#!.*\bphp\b", "php"),
            (r"^<\?xml", "xml"),
            (r"(?i)^<!doctype html", "html"),
            (r"^<\?php", "php"),
        ]
        .into_iter()
        .filter_map(|(re, id)| Some((Regex::new(re).ok()?, id)))
        .collect()
    });
    rules.iter().find(|(re, _)| re.is_match(line)).and_then(|(_, id)| by_id(id))
}

/// The mode of a file by its name, then by its first line. The user's own languages come first.
pub fn detect(path: &str, first_line: &str, user: &[Arc<Udl>]) -> Mode {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_lowercase();
    if let Some(u) = user.iter().find(|u| u.extensions.iter().any(|e| name.ends_with(&e.to_lowercase())) || u.first_line.as_ref().is_some_and(|re| re.is_match(first_line))) {
        return of_udl(u);
    }
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let known = TABLE.iter().find(|i| split(i.names).any(|n| n == name)).or_else(|| TABLE.iter().find(|i| !ext.is_empty() && split(i.ext).any(|e| e == ext)));
    known.and_then(|i| by_id(i.id)).or_else(|| by_first_line(first_line)).cloned().unwrap_or_else(plain_text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_get_their_language() {
        let id = |p: &str, first: &str| detect(p, first, &[]).id;
        for (p, want) in [
            ("/a/b.rs", "rust"),
            (r"C:\x\Program.CS", "csharp"),
            ("Dockerfile", "dockerfile"),
            ("/x/CMakeLists.txt", "shell"),
            ("Jenkinsfile", "java"),
            ("a.tsx", "typescriptreact"),
            (".gitignore", "shell"),
            (".env", "ini"),
            ("a.h", "cpp"),
            ("notes.unknown", "plaintext"),
            ("app.config", "xml"),
        ] {
            assert_eq!(id(p, ""), want, "{p}");
        }
        assert_eq!((id("run", "#!/usr/bin/env python3"), id("x", "<?xml version"), id("x", "<!DOCTYPE HTML>"), id("x.txt", "#!/bin/sh")), ("python".into(), "xml".into(), "html".into(), "plaintext".into()));
    }

    #[test]
    fn own_languages_come_first() {
        let u = Arc::new(crate::udl::parse(&serde_json::json!({ "id": "mylang", "name": "My", "extensions": [".rs"], "firstLine": "^%my" })).unwrap());
        assert_eq!(detect("a.RS", "", &[u.clone()]).name, "My");
        assert_eq!(detect("a.txt", "%my 1", &[u.clone()]).id, "mylang");
        assert_eq!(detect("a.py", "", &[u]).id, "python");
    }

    #[test]
    fn the_table_is_consistent() {
        let mut ids: Vec<_> = TABLE.iter().map(|i| i.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), TABLE.len());
        assert_eq!(built_in().len(), TABLE.len());
        // every grammar is reachable
        assert!(Language::ALL.iter().all(|l| TABLE.iter().any(|i| i.grammar == Some(*l))));
        assert_eq!(comments(by_id("html").unwrap()).1, Some(("<!--".into(), "-->".into())));
        assert_eq!(comments(by_id("python").unwrap()).0.as_deref(), Some("#"));
        assert_eq!(comments(by_id("bat").unwrap()).0.as_deref(), Some("rem"));
        assert_eq!(extensions("rust"), ".rs");
        let go = by_id("go").unwrap().custom.clone().unwrap();
        assert_eq!(go.0.line("func f() // x", Default::default()).0.len(), 3);
    }
}
