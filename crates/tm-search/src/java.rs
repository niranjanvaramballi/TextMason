//! Lightweight Java symbol extraction and resolution (port of src/core/javaSymbols.mjs, FR-L07). No JDK or language
//! server: a tolerant lexical parser that is good enough for Ctrl+Click navigation.
//!
//! All positions are UTF-16 code units, like the JS original. `strip_java` therefore returns pure ASCII with exactly
//! one byte per UTF-16 unit of the source, so byte offsets in the stripped text are the UI's offsets.
use fancy_regex::Regex as Fancy;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

const IDENT: &str = r"[A-Za-z_$][A-Za-z0-9_$]*";
const KEYWORDS: &str = "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for goto if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while var record yield sealed permits non-sealed true false null";

fn keywords() -> &'static HashSet<&'static str> {
    static K: OnceLock<HashSet<&'static str>> = OnceLock::new();
    K.get_or_init(|| KEYWORDS.split(' ').collect())
}

/// JavaScript's `\s`, which also covers NBSP, the BOM and the Unicode space separators.
fn js_space(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Replace comments and string, char and text-block literals with spaces, keeping offsets and newlines.
pub fn strip_java(src: &str) -> String {
    let units: Vec<u16> = src.encode_utf16().collect();
    let n = units.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
    for c in src.chars() {
        if c.is_ascii() {
            out.push(c as u8);
        } else {
            out.extend(std::iter::repeat(if js_space(c) { b' ' } else { b'#' }).take(c.len_utf16()));
        }
    }
    let at = |i: usize| units.get(i).copied().unwrap_or(0);
    let find = |pat: &[u16], from: usize| -> Option<usize> { (from..n.saturating_sub(pat.len() - 1)).find(|&i| units[i..i + pat.len()] == *pat) };
    let blank = |out: &mut Vec<u8>, a: usize, b: usize| {
        for byte in out.iter_mut().take(b).skip(a) {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
    };
    let (slash, star, quote, apos, nl, bs) = (b'/' as u16, b'*' as u16, b'"' as u16, b'\'' as u16, b'\n' as u16, b'\\' as u16);
    let mut i = 0;
    while i < n {
        let (c, d) = (units[i], at(i + 1));
        if c == slash && d == slash {
            let end = find(&[nl], i).unwrap_or(n);
            blank(&mut out, i, end);
            i = end;
        } else if c == slash && d == star {
            let end = find(&[star, slash], i + 2).map_or(n, |e| e + 2);
            blank(&mut out, i, end);
            i = end;
        } else if c == quote && d == quote && at(i + 2) == quote {
            let end = find(&[quote, quote, quote], i + 3).map_or(n, |e| e + 3);
            blank(&mut out, i, end);
            i = end;
        } else if c == quote || c == apos {
            let mut j = i + 1;
            while j < n && units[j] != c && units[j] != nl {
                if units[j] == bs {
                    j += 1;
                }
                j += 1;
            }
            blank(&mut out, i, (j + 1).min(n));
            i = j + 1;
        } else {
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

fn line_starts(text: &str) -> Vec<usize> {
    let mut s = vec![0];
    s.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
    s
}

fn pos_of(starts: &[usize], idx: usize) -> (usize, usize) {
    let (mut lo, mut hi) = (0, starts.len() - 1);
    while lo < hi {
        let m = (lo + hi + 1) >> 1;
        if starts[m] <= idx {
            lo = m;
        } else {
            hi = m - 1;
        }
    }
    (lo + 1, idx - starts[lo] + 1)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Import {
    pub name: String,
    #[serde(rename = "static")]
    pub is_static: bool,
    pub wildcard: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TypeInfo {
    pub kind: String,
    pub simple: String,
    pub qualified: String,
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Member {
    pub kind: String,
    pub name: String,
    pub owner: String,
    pub line: usize,
    pub column: usize,
    pub offset: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Info {
    pub package: String,
    pub imports: Vec<Import>,
    pub types: Vec<TypeInfo>,
    pub members: Vec<Member>,
}

struct Patterns {
    package: Regex,
    import: Regex,
    type_decl: Regex,
    method: Regex,
    field: Regex,
    prev_decl: Regex,
    new_before: Regex,
    prev_op: Regex,
    ctor_prefix: Regex,
    return_before: Regex,
    after_params: Regex,
    after_default: Regex,
    only_space_commas: Regex,
    comma_end: Regex,
    continuation: Regex,
    enum_const: Fancy,
    var_init: Regex,
}

fn patterns() -> &'static Patterns {
    static P: OnceLock<Patterns> = OnceLock::new();
    P.get_or_init(|| {
        let qn = format!(r"{IDENT}(?:\s*\.\s*{IDENT})*");
        let re = |s: &str| Regex::new(s).expect("static pattern");
        Patterns {
            package: re(&format!(r"\bpackage\s+({qn})\s*;")),
            import: re(&format!(r"\bimport\s+(static\s+)?({qn})(\s*\.\s*\*)?\s*;")),
            type_decl: re(&format!(r"(@interface|\b(?:class|interface|enum|record))\s+({IDENT})")),
            method: re(&format!(r"({IDENT})\s*\(")),
            // the JS pattern used a lookahead for the delimiter; consuming it is equivalent because a delimiter can never start the next identifier
            field: re(&format!(r"({IDENT})\s*[=;,]")),
            prev_decl: re(r"[A-Za-z0-9_$>\]]\s+$"),
            new_before: re(r"\bnew\s+$"),
            prev_op: re(r"[.=(,!&|?:+\-*/]\s*$"),
            ctor_prefix: re(r"(?:^|[;{}]|\b(?:public|protected|private)\b)\s*(?:@\w+(?:\([^)]*\))?\s*)*$"),
            return_before: re(r"\breturn\s+$|\bthrow\s+$"),
            after_params: re(r"^\s*(?:throws\s[^{;]+)?[{;]"),
            after_default: re(r"^\s*default\b"),
            only_space_commas: re(r"^[\s,]*$"),
            comma_end: re(r",\s*$"),
            continuation: re(r"^\s*(?:@\w+\s+)*(?:[\w$]+\s+)*[\w$.]+(?:<[^;]*>)?(?:\[\])*\s+[\w$]+"),
            enum_const: Fancy::new(&format!(r"(?:^|,)\s*(?:@\w+\s*)*({IDENT})\s*(?=[({{,]|$)")).expect("static pattern"),
            var_init: re(&format!(r"^\s*=\s*(?:new\s+({qn})|\(\s*({qn})\s*\))")),
        }
    })
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

struct RawType {
    kind: String,
    simple: String,
    name_idx: usize,
    open: usize,
    body_depth: i32,
    close: usize,
    parent: Option<usize>,
}

/// Parse a Java source file into package, imports, types and members.
pub fn parse_java(src: &str) -> Info {
    parse_stripped(&strip_java(src))
}

fn last_index_of(text: &str, c: char, from: usize) -> Option<usize> {
    text[..(from + 1).min(text.len())].rfind(c)
}

fn parse_stripped(text: &str) -> Info {
    let p = patterns();
    let starts = line_starts(text);
    let pkg = p.package.captures(text).map(|c| squash(&c[1])).unwrap_or_default();
    let imports = p
        .import
        .captures_iter(text)
        .map(|m| Import { name: squash(&m[2]), is_static: m.get(1).is_some(), wildcard: m.get(3).is_some() })
        .collect();

    let bytes = text.as_bytes();
    let mut depth = vec![0i32; bytes.len() + 1];
    let mut dd = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        depth[i] = dd;
        if b == b'{' {
            dd += 1;
        } else if b == b'}' {
            dd = (dd - 1).max(0);
        }
    }
    depth[bytes.len()] = dd;

    let mut raw: Vec<RawType> = Vec::new();
    for m in p.type_decl.captures_iter(text) {
        let whole = m.get(0).map_or(0, |w| w.start());
        let before = text[whole.saturating_sub(20)..whole].trim_end();
        if before.ends_with('.') || before.ends_with("::") {
            continue;
        }
        let name_idx = m.get(2).map_or(0, |g| g.start());
        let Some(open) = text[name_idx..].find('{').map(|i| i + name_idx) else { continue };
        let kw = &m[1];
        if let Some(semi) = text[name_idx..].find(';').map(|i| i + name_idx) {
            if semi < open && kw != "record" {
                continue;
            }
        }
        let kind = if kw == "@interface" { "annotation".to_string() } else { kw.to_string() };
        raw.push(RawType { kind, simple: m[2].to_string(), name_idx, open, body_depth: depth[open] + 1, close: 0, parent: None });
    }
    for t in raw.iter_mut() {
        let mut d = 0;
        t.close = bytes.len();
        for (i, &b) in bytes.iter().enumerate().skip(t.open) {
            if b == b'{' {
                d += 1;
            } else if b == b'}' {
                d -= 1;
                if d == 0 {
                    t.close = i;
                    break;
                }
            }
        }
    }
    let type_at = |raw: &[RawType], idx: usize| -> Option<usize> {
        let mut best: Option<usize> = None;
        for (k, t) in raw.iter().enumerate() {
            if t.open < idx && idx < t.close && best.map_or(true, |b| t.open > raw[b].open) {
                best = Some(k);
            }
        }
        best
    };
    let parents: Vec<Option<usize>> = raw.iter().map(|t| type_at(&raw, t.name_idx)).collect();
    for (t, par) in raw.iter_mut().zip(parents) {
        t.parent = par;
    }
    fn qual(raw: &[RawType], k: usize) -> String {
        match raw[k].parent {
            Some(p) => format!("{}.{}", qual(raw, p), raw[k].simple),
            None => raw[k].simple.clone(),
        }
    }
    let types: Vec<TypeInfo> = (0..raw.len())
        .map(|k| {
            let (line, column) = pos_of(&starts, raw[k].name_idx);
            TypeInfo { kind: raw[k].kind.clone(), simple: raw[k].simple.clone(), qualified: qual(&raw, k), line, column, offset: raw[k].name_idx }
        })
        .collect();

    let kw = keywords();
    let mut members: Vec<Member> = Vec::new();
    let push = |members: &mut Vec<Member>, kind: &str, name: &str, owner: String, offset: usize| {
        let (line, column) = pos_of(&starts, offset);
        members.push(Member { kind: kind.into(), name: name.into(), owner, line, column, offset });
    };
    for m in p.method.captures_iter(text) {
        let g = m.get(1).expect("group 1");
        let (name, idx) = (g.as_str(), g.start());
        if kw.contains(name) {
            continue;
        }
        let Some(t) = type_at(&raw, idx) else { continue };
        if depth[idx] != raw[t].body_depth {
            continue;
        }
        let prev = &text[idx.saturating_sub(200)..idx];
        if !p.prev_decl.is_match(prev) || p.new_before.is_match(prev) || p.prev_op.is_match(prev) {
            // a constructor is the only declaration allowed to look like this: name equals the type's, preceded by a modifier or member start
            if !(name == raw[t].simple && p.ctor_prefix.is_match(prev)) {
                continue;
            }
        }
        if p.return_before.is_match(prev) {
            continue;
        }
        let after = text[idx..].find(')').map_or("", |c| {
            let from = idx + c + 1;
            &text[from..(from + 199).min(text.len())]
        });
        if !p.after_params.is_match(after) && !p.after_default.is_match(after) {
            continue;
        }
        push(&mut members, if name == raw[t].simple { "constructor" } else { "method" }, name, qual(&raw, t), idx);
    }
    for m in p.field.captures_iter(text) {
        let g = m.get(1).expect("group 1");
        let (name, idx) = (g.as_str(), g.start());
        if kw.contains(name) {
            continue;
        }
        let Some(t) = type_at(&raw, idx) else { continue };
        if depth[idx] != raw[t].body_depth {
            continue;
        }
        let line_start = text[..idx].rfind('\n').map_or(0, |i| i + 1);
        let stmt_start = [Some(line_start), last_index_of(text, ';', idx).map(|i| i + 1), last_index_of(text, '{', idx).map(|i| i + 1), last_index_of(text, '}', idx).map(|i| i + 1)]
            .into_iter()
            .flatten()
            .max()
            .unwrap_or(0);
        let prefix = &text[stmt_start..idx];
        if raw[t].kind == "enum" && p.only_space_commas.is_match(prefix) {
            push(&mut members, "enumConstant", name, qual(&raw, t), idx);
            continue;
        }
        let continuation = p.comma_end.is_match(prefix) && p.continuation.is_match(prefix);
        if !continuation && (!p.prev_decl.is_match(prefix) || prefix.contains('=') || prefix.contains('(')) {
            continue;
        }
        push(&mut members, "field", name, qual(&raw, t), idx);
    }
    // enum constants with arguments or bodies: NAME(...) or NAME {
    for t in (0..raw.len()).filter(|&k| raw[k].kind == "enum") {
        let body = &text[(raw[t].open + 1).min(raw[t].close)..raw[t].close];
        let head = body.find(';').map_or(body, |e| &body[..e]);
        for m in p.enum_const.captures_iter(head).flatten() {
            let (whole, name) = (m.get(0).expect("whole"), m.get(1).expect("name"));
            let off = raw[t].open + 1 + whole.start() + whole.as_str().rfind(name.as_str()).unwrap_or(0);
            if depth[off] != raw[t].body_depth || members.iter().any(|x| x.offset == off) {
                continue;
            }
            push(&mut members, "enumConstant", name.as_str(), qual(&raw, t), off);
        }
    }
    Info { package: pkg, imports, types, members }
}

/// One entry of the workspace index: a type and where it lives.
#[derive(Clone, Debug, PartialEq)]
pub struct TypeEntry {
    pub file: String,
    pub package: String,
    pub t: TypeInfo,
}

impl TypeEntry {
    fn fqn(&self) -> String {
        if self.package.is_empty() {
            self.t.qualified.clone()
        } else {
            format!("{}.{}", self.package, self.t.qualified)
        }
    }
}

/// Workspace index: file -> parsed info, simple name -> entries (in insertion order).
#[derive(Default)]
pub struct JavaIndex {
    pub files: HashMap<String, Info>,
    pub by_simple: HashMap<String, Vec<TypeEntry>>,
}

impl JavaIndex {
    pub fn update(&mut self, file: &str, src: &str) {
        let info = parse_java(src);
        self.update_parsed(file, info);
    }

    /// Insert already-parsed info (from the on-disk cache).
    pub fn update_parsed(&mut self, file: &str, info: Info) {
        self.remove(file);
        for t in &info.types {
            self.by_simple.entry(t.simple.clone()).or_default().push(TypeEntry { file: file.to_string(), package: info.package.clone(), t: t.clone() });
        }
        self.files.insert(file.to_string(), info);
    }

    pub fn remove(&mut self, file: &str) {
        let Some(info) = self.files.remove(file) else { return };
        for t in &info.types {
            if let Some(arr) = self.by_simple.get_mut(&t.simple) {
                arr.retain(|e| e.file != file);
                if arr.is_empty() {
                    self.by_simple.remove(&t.simple);
                }
            }
        }
    }

    pub fn clear(&mut self) {
        self.files.clear();
        self.by_simple.clear();
    }

    pub fn size(&self) -> usize {
        self.files.len()
    }
}

struct Ctx<'a> {
    file: &'a str,
    info: &'a Info,
}

/// Resolve a type name referenced from `ctx`: simple (`Foo`), nested (`Outer.Inner`) or fully qualified.
/// Returns candidate locations, best first; empty if unresolved.
fn resolve_type(name: &str, ctx: &Ctx, index: &JavaIndex) -> Vec<TypeEntry> {
    let parts: Vec<&str> = name.split('.').collect();
    let simple = parts[parts.len() - 1];
    let all: &[TypeEntry] = index.by_simple.get(simple).map_or(&[], |v| v.as_slice());
    let suffix = format!(".{name}");
    let local: Vec<TypeEntry> = ctx
        .info
        .types
        .iter()
        .filter(|t| t.qualified == name || t.qualified.ends_with(&suffix) || (parts.len() == 1 && t.simple == name))
        .map(|t| TypeEntry { file: ctx.file.to_string(), package: ctx.info.package.clone(), t: t.clone() })
        .collect();
    if !local.is_empty() {
        return local;
    }
    let pick = |f: &dyn Fn(&TypeEntry) -> bool| -> Vec<TypeEntry> { all.iter().filter(|e| f(e)).cloned().collect() };
    if parts.len() > 1 {
        let exact = pick(&|e| e.fqn() == name || e.t.qualified == name || e.fqn().ends_with(&suffix));
        if !exact.is_empty() {
            return exact;
        }
    }
    let head = parts[0];
    let explicit: Vec<&Import> = ctx.info.imports.iter().filter(|i| !i.wildcard && !i.is_static && i.name.rsplit('.').next() == Some(head)).collect();
    for imp in &explicit {
        let target = if parts.len() > 1 { format!("{}.{}", imp.name, parts[1..].join(".")) } else { imp.name.clone() };
        let hit = pick(&|e| e.fqn() == target);
        if !hit.is_empty() {
            return hit;
        }
    }
    let same_pkg = pick(&|e| e.package == ctx.info.package && (e.t.qualified == name || e.t.qualified == simple));
    if !same_pkg.is_empty() {
        return same_pkg;
    }
    let wild: Vec<&str> = ctx.info.imports.iter().filter(|i| i.wildcard && !i.is_static).map(|i| i.name.as_str()).collect();
    let via_wild = pick(&|e| wild.contains(&e.package.as_str()) && e.t.qualified == name);
    if !via_wild.is_empty() {
        return via_wild;
    }
    let nested: Vec<&str> = ctx.info.imports.iter().filter(|i| i.wildcard).map(|i| i.name.as_str()).collect();
    let via_nested = pick(&|e| nested.iter().any(|p| e.fqn() == format!("{p}.{simple}")));
    if !via_nested.is_empty() {
        return via_nested;
    }
    if !explicit.is_empty() {
        return vec![]; // explicitly imported from outside the workspace (e.g. the JDK): do not guess
    }
    let top = pick(&|e| e.t.qualified == name);
    if top.is_empty() {
        all.to_vec()
    } else {
        top
    }
}

pub struct LocalDecl {
    pub ty: String,
    pub offset: usize,
    pub line: usize,
    pub column: usize,
}

/// Find the declaration of variable or parameter `name` before `offset` and its declared type.
fn find_local_declaration(text: &str, starts: &[usize], name: &str, offset: Option<usize>) -> Option<LocalDecl> {
    let upto = &text[..offset.unwrap_or(text.len()).min(text.len())];
    let qn = format!(r"{IDENT}(?:\s*\.\s*{IDENT})*");
    let pat = format!(r"\b({qn})(?:\s*<[^;{{}}()]*?>)?(?:\s*\[\s*\])*\s+({})(?=\s*(?:[=;,):]|\bin\b))", regex::escape(name));
    let re = Fancy::new(&pat).ok()?;
    let kw = keywords();
    let mut last: Option<(String, usize)> = None;
    for m in re.captures_iter(upto).flatten() {
        let t = squash(&m[1]);
        if kw.contains(t.as_str()) && t != "var" {
            continue;
        }
        if ["return", "new", "throw", "else", "case"].contains(&t.as_str()) {
            continue;
        }
        last = Some((t, m.get(2).map_or(0, |g| g.start())));
    }
    let (mut ty, off) = last?;
    if ty == "var" {
        // `var x = new Type(...)` / `var x = (Type) ...`
        let after = &upto[(off + name.len()).min(upto.len())..];
        if let Some(init) = patterns().var_init.captures(after) {
            if let Some(g) = init.get(1).or_else(|| init.get(2)) {
                ty = squash(g.as_str());
            }
        }
    }
    let (line, column) = pos_of(starts, off);
    Some(LocalDecl { ty, offset: off, line, column })
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Hit {
    pub file: String,
    pub kind: String,
    pub name: Option<String>,
    pub simple: Option<String>,
    pub qualified: Option<String>,
    pub owner: Option<String>,
    pub package: Option<String>,
    pub line: usize,
    pub column: usize,
}

impl Hit {
    fn from_type(e: &TypeEntry) -> Hit {
        Hit { file: e.file.clone(), kind: e.t.kind.clone(), simple: Some(e.t.simple.clone()), qualified: Some(e.t.qualified.clone()), package: Some(e.package.clone()), line: e.t.line, column: e.t.column, ..Default::default() }
    }

    fn from_member(file: &str, m: &Member) -> Hit {
        Hit { file: file.to_string(), kind: m.kind.clone(), name: Some(m.name.clone()), owner: Some(m.owner.clone()), line: m.line, column: m.column, ..Default::default() }
    }
}

pub struct Query<'a> {
    pub file: &'a str,
    pub src: &'a str,
    pub word: &'a str,
    pub qualifier: Option<&'a str>,
    pub offset: Option<usize>,
}

fn types_to_hits(v: &[TypeEntry]) -> Vec<Hit> {
    v.iter().map(Hit::from_type).collect()
}

/// Resolve the identifier under the caret. `read_file` supplies the source of owner files not yet indexed.
pub fn resolve_java_symbol(q: &Query, index: &JavaIndex, read_file: &dyn Fn(&str) -> Option<String>) -> Vec<Hit> {
    let stripped = strip_java(q.src);
    let starts = line_starts(&stripped);
    let info = parse_stripped(&stripped);
    let ctx = Ctx { file: q.file, info: &info };
    let members_of = |entries: &[TypeEntry]| -> Vec<Hit> {
        let mut out = Vec::new();
        for e in entries {
            let parsed;
            let finfo: &Info = if e.file == q.file {
                &info
            } else if let Some(i) = index.files.get(&e.file) {
                i
            } else if let Some(s) = read_file(&e.file) {
                parsed = parse_java(&s);
                &parsed
            } else {
                continue;
            };
            out.extend(finfo.members.iter().filter(|m| m.name == q.word && m.owner == e.t.qualified).map(|m| Hit::from_member(&e.file, m)));
        }
        out
    };
    let own_members = || -> Vec<Hit> { info.members.iter().filter(|m| m.name == q.word).map(|m| Hit::from_member(q.file, m)).collect() };

    if let Some(qual) = q.qualifier.filter(|s| !s.is_empty()) {
        if qual == "this" || qual == "super" {
            let own = own_members();
            if !own.is_empty() {
                return own;
            }
        }
        let last_seg = qual.rsplit('.').next().unwrap_or(qual);
        let mut owners = if last_seg.chars().next().is_some_and(|c| c.is_ascii_uppercase()) { resolve_type(qual, &ctx, index) } else { vec![] };
        if owners.is_empty() {
            let decl = find_local_declaration(&stripped, &starts, last_seg, q.offset);
            let field_decl = if decl.is_none() { info.members.iter().find(|m| m.kind == "field" && m.name == qual) } else { None };
            let type_name = match (&decl, field_decl) {
                (Some(d), _) => Some(d.ty.clone()),
                (None, Some(f)) => find_local_declaration(&stripped, &starts, &f.name, Some(f.offset + f.name.len() + 1)).map(|d| d.ty),
                _ => None,
            };
            if let Some(tn) = type_name.filter(|t| t != "var") {
                owners = resolve_type(&tn, &ctx, index);
            }
        }
        if !owners.is_empty() {
            let mem = members_of(&owners);
            if !mem.is_empty() {
                return mem;
            }
            let nested = resolve_type(&format!("{}.{}", owners[0].t.qualified, q.word), &ctx, index);
            if !nested.is_empty() {
                return types_to_hits(&nested);
            }
        }
        let as_type = resolve_type(&format!("{qual}.{}", q.word), &ctx, index);
        if !as_type.is_empty() {
            return types_to_hits(&as_type);
        }
    }
    if q.word.chars().next().is_some_and(|c| c.is_ascii_uppercase() || c == '_' || c == '$') || index.by_simple.contains_key(q.word) {
        let t = resolve_type(q.word, &ctx, index);
        if !t.is_empty() {
            return types_to_hits(&t);
        }
    }
    let mut results = Vec::new();
    let local = find_local_declaration(&stripped, &starts, q.word, q.offset);
    if let Some(l) = &local {
        if let Some(own0) = info.members.iter().find(|m| m.offset == l.offset) {
            return vec![Hit::from_member(q.file, own0)];
        }
        if Some(l.offset) != q.offset {
            results.push(Hit { file: q.file.to_string(), kind: "local".into(), name: Some(q.word.to_string()), line: l.line, column: l.column, ..Default::default() });
        }
    }
    if results.is_empty() {
        let own = own_members();
        if !own.is_empty() {
            return own;
        }
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: &str = "package com.acme.order;

import com.acme.util.Util;
import com.acme.model.*;
import java.util.List;

/** Service. class Fake { } */
public class OrderService extends BaseService {
    private final OrderRepository repo;
    private List<Order> cache = null, other;
    static final String NAME = \"class NotAType {\";

    public OrderService(OrderRepository repo) { this.repo = repo; }

    public Order place(Customer c, int qty) {
        Order o = new Order(c);
        Util.log(OrderService.class.getName());
        repo.save(o);
        Status s = Status.NEW;
        return o;
    }

    private static class Helper implements Runnable {
        public void run() {}
    }

    enum Mode { FAST, SAFE(\"x\") { }, SLOW; Mode() {} Mode(String s) {} }
}
";
    const BASE: &str = "/ws/src/main/java/com/acme/";

    fn index() -> JavaIndex {
        let mut ix = JavaIndex::default();
        let files = [
            ("order/OrderService.java", ORDER),
            ("order/BaseService.java", "package com.acme.order;\npublic abstract class BaseService {}\n"),
            ("order/OrderRepository.java", "package com.acme.order;\npublic interface OrderRepository {\n  void save(com.acme.model.Order o);\n}\n"),
            ("model/Order.java", "package com.acme.model;\npublic class Order {\n  public Order(Customer c) {}\n}\n"),
            ("model/Customer.java", "package com.acme.model;\npublic record Customer(String name) {}\n"),
            ("model/Status.java", "package com.acme.model;\npublic enum Status { NEW, DONE }\n"),
            ("util/Util.java", "package com.acme.util;\npublic final class Util {\n  public static void log(String s) {}\n}\n"),
        ];
        for (f, s) in files {
            ix.update(&format!("{BASE}{f}"), s);
        }
        ix.update("/ws/src/main/java/com/other/Util.java", "package com.other;\npublic class Util {}\n");
        ix
    }

    fn file() -> String {
        format!("{BASE}order/OrderService.java")
    }

    fn at(needle: &str) -> usize {
        ORDER.find(needle).unwrap()
    }

    fn resolve(ix: &JavaIndex, src: &str, word: &str, qualifier: Option<&str>, offset: usize) -> Vec<Hit> {
        resolve_java_symbol(&Query { file: &file(), src, word, qualifier, offset: Some(offset) }, ix, &|_| None)
    }

    #[test]
    fn strip_blanks_comments_and_strings_keeping_offsets() {
        let s = strip_java(ORDER);
        assert_eq!(s.len(), ORDER.len());
        assert!(!s.contains("class Fake") && !s.contains("NotAType"));
        assert_eq!(strip_java("a /* x */ b // c\nd \"q\\\"r\" 'c' \"\"\"t\nt\"\"\" e"), "a         b     \nd                \n     e");
    }

    #[test]
    fn strip_keeps_utf16_offsets() {
        let s = strip_java("é😀x // ü\nint \u{a0}y;");
        assert_eq!(s.len(), "é😀x // ü\nint \u{a0}y;".encode_utf16().count());
        assert!(s.is_ascii());
        assert_eq!(&s[3..4], "x");
        assert_eq!(strip_java("\"unterminated"), "             ");
        assert_eq!(strip_java("/* open"), "       ");
        assert_eq!(strip_java("\"\"\"open"), "       ");
    }

    #[test]
    fn parse_finds_package_imports_nested_types_members() {
        let info = parse_java(ORDER);
        assert_eq!(info.package, "com.acme.order");
        assert_eq!(info.imports.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["com.acme.util.Util", "com.acme.model", "java.util.List"]);
        assert!(info.imports[1].wildcard && !info.imports[0].wildcard);
        assert_eq!(info.types.iter().map(|t| t.qualified.as_str()).collect::<Vec<_>>(), ["OrderService", "OrderService.Helper", "OrderService.Mode"]);
        assert_eq!(info.types[0].line, 8);
        assert_eq!(info.types[0].column, 14);
        let names: Vec<String> = info.members.iter().map(|m| format!("{}:{}", m.kind, m.name)).collect();
        for n in ["field:repo", "field:cache", "field:other", "field:NAME", "constructor:OrderService", "method:place", "method:run", "enumConstant:FAST", "enumConstant:SAFE", "enumConstant:SLOW"] {
            assert!(names.contains(&n.to_string()), "{n} in {names:?}");
        }
        for n in ["method:log", "method:save", "field:o"] {
            assert!(!names.contains(&n.to_string()), "{n} must not be a member");
        }
    }

    #[test]
    fn parse_edge_cases() {
        let info = parse_java("package a . b ;\nimport static x.Y.z;\nimport p . q . * ;\n@interface Ann { int v() default 1; }\nclass A { Object o = Foo.class; int m() { return 1; } abstract void n() throws E; }");
        assert_eq!(info.package, "a.b");
        assert!(info.imports[0].is_static && info.imports[1].wildcard && info.imports[1].name == "p.q");
        assert_eq!(info.types.iter().map(|t| (t.kind.as_str(), t.simple.as_str())).collect::<Vec<_>>(), [("annotation", "Ann"), ("class", "A")]);
        let m: Vec<_> = info.members.iter().map(|m| format!("{}:{}", m.kind, m.name)).collect();
        assert!(m.contains(&"method:v".to_string()) && m.contains(&"method:m".to_string()) && m.contains(&"method:n".to_string()) && m.contains(&"field:o".to_string()), "{m:?}");
        // "new Foo().class;" style text has no body
        assert!(parse_java("x = new Foo().class;").types.is_empty());
        assert!(parse_java("class NoBody").types.is_empty());
        assert!(parse_java("").types.is_empty());
        let rec = parse_java("record P(int x) { }");
        assert_eq!(rec.types[0].kind, "record");
        let unclosed = parse_java("class U { int a;");
        assert_eq!(unclosed.members.len(), 1);
        assert_eq!(parse_java("class E { Foo f() { return bar(); } }").members.len(), 1);
    }

    #[test]
    fn enum_constants_with_bodies_and_annotations() {
        let info = parse_java("enum E { @Deprecated A, B(1) { void f() {} }, C; E() {} }");
        let c: Vec<_> = info.members.iter().filter(|m| m.kind == "enumConstant").map(|m| m.name.as_str()).collect();
        // `@Deprecated A` looks like a field declaration to the lexer, exactly as in the JS parser
        assert_eq!(c, ["C", "B"], "{:?}", info.members);
    }

    #[test]
    fn resolve_type_rules() {
        let ix = index();
        let info = parse_java(ORDER);
        let f = file();
        let ctx = Ctx { file: &f, info: &info };
        let r = resolve_type("Util", &ctx, &ix);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].file, format!("{BASE}util/Util.java"));
        assert_eq!(resolve_type("OrderRepository", &ctx, &ix)[0].file, format!("{BASE}order/OrderRepository.java"));
        assert_eq!(resolve_type("Customer", &ctx, &ix)[0].file, format!("{BASE}model/Customer.java"));
        assert_eq!(resolve_type("Status", &ctx, &ix)[0].t.kind, "enum");
        assert_eq!(resolve_type("com.other.Util", &ctx, &ix)[0].file, "/ws/src/main/java/com/other/Util.java");
        assert!(resolve_type("List", &ctx, &ix).is_empty());
        assert_eq!(resolve_type("Helper", &ctx, &ix)[0].t.qualified, "OrderService.Helper");
        assert_eq!(resolve_type("OrderService.Mode", &ctx, &ix)[0].file, f);
        // not imported anywhere: falls back to every candidate with that simple name
        let lone = parse_java("class Q {}");
        let ctx2 = Ctx { file: "/q/Q.java", info: &lone };
        assert_eq!(resolve_type("Util", &ctx2, &ix).len(), 2);
        // import of a nested type through a wildcard on the outer class
        let mut ix2 = JavaIndex::default();
        ix2.update("/o/Outer.java", "package o;\npublic class Outer { public static class In {} }");
        let user = parse_java("package u;\nimport o.Outer.*;\nclass U {}");
        assert_eq!(resolve_type("In", &Ctx { file: "/u/U.java", info: &user }, &ix2)[0].t.qualified, "Outer.In");
        let explicit_nested = parse_java("package u;\nimport o.Outer;\nclass U {}");
        assert_eq!(resolve_type("Outer.In", &Ctx { file: "/u/U.java", info: &explicit_nested }, &ix2)[0].t.simple, "In");
    }

    #[test]
    fn ctrl_click_cases_from_the_js_suite() {
        let ix = index();
        let r = resolve(&ix, ORDER, "Order", None, at("Order(c)"));
        assert_eq!(r[0].file, format!("{BASE}model/Order.java"));
        assert_eq!(r[0].line, 2);
        let r = resolve(&ix, ORDER, "log", Some("Util"), at("log("));
        assert_eq!((r[0].file.as_str(), r[0].line), ("/ws/src/main/java/com/acme/util/Util.java", 3));
        let e = resolve(&ix, ORDER, "NEW", Some("Status"), at("NEW;"));
        assert_eq!(e[0].file, format!("{BASE}model/Status.java"));
        let r = resolve(&ix, ORDER, "save", Some("repo"), at("save(o)"));
        assert_eq!((r[0].file.as_str(), r[0].line), ("/ws/src/main/java/com/acme/order/OrderRepository.java", 3));
        let r = resolve(&ix, ORDER, "o", None, at("save(o)") + 5);
        assert_eq!((r[0].kind.as_str(), r[0].line), ("local", 16));
        let f = resolve(&ix, ORDER, "cache", None, ORDER.len() - 5);
        assert_eq!(f[0].kind, "field");
        let nested = format!("{ORDER}\n// Helper");
        assert_eq!(resolve(&ix, &nested, "Helper", None, 0)[0].qualified.as_deref(), Some("OrderService.Helper"));
    }

    #[test]
    fn qualifier_paths() {
        let ix = index();
        let own = resolve(&ix, ORDER, "repo", Some("this"), 0);
        assert_eq!(own[0].kind, "field");
        let nested = resolve(&ix, ORDER, "Inner", Some("Outer"), 0);
        assert!(nested.is_empty());
        // Outer.Inner as a qualified type name
        let mut ix2 = index();
        ix2.update("/o/Outer.java", "package o;\npublic class Outer { public static class In {} }");
        let src = "package u;\nimport o.Outer;\nclass U { void m() { Outer.In x; } }";
        let r = resolve_java_symbol(&Query { file: "/u/U.java", src, word: "In", qualifier: Some("Outer"), offset: Some(0) }, &ix2, &|_| None);
        assert_eq!(r[0].qualified.as_deref(), Some("Outer.In"));
        // `var x = new Order(c)` infers the declared type
        let src = "package p;\nimport com.acme.model.Order;\nclass V { void m() { var x = new Order(null); x.Order(); } }";
        let off = src.find("x.Order").unwrap();
        let r = resolve_java_symbol(&Query { file: "/p/V.java", src, word: "Order", qualifier: Some("x"), offset: Some(off) }, &ix, &|_| None);
        assert_eq!(r[0].kind, "constructor");
        // owners that are not indexed yet are parsed through `read_file`
        let mut ix3 = JavaIndex::default();
        ix3.update("/n/N.java", "class N { void go() {} }");
        ix3.files.remove("/n/N.java");
        let src = "class M { N n; void m() { n.go(); } }";
        let read = |f: &str| (f == "/n/N.java").then(|| "class N { void go() {} }".to_string());
        let r = resolve_java_symbol(&Query { file: "/m/M.java", src, word: "go", qualifier: Some("n"), offset: Some(src.find("n.go").unwrap()) }, &ix3, &read);
        assert_eq!(r[0].file, "/n/N.java");
        let none = resolve_java_symbol(&Query { file: "/m/M.java", src, word: "go", qualifier: Some("n"), offset: None }, &ix3, &|_| None);
        assert!(none.is_empty());
        // go-to-class with an empty source, as the "Go to Java Class" command does
        let r = resolve_java_symbol(&Query { file: "/__none__.java", src: "", word: "Util", qualifier: None, offset: Some(0) }, &ix, &|_| None);
        assert_eq!(r.len(), 3 - 1);
        let r = resolve_java_symbol(&Query { file: "/__none__.java", src: "", word: "Util", qualifier: Some("com.acme.util"), offset: Some(0) }, &ix, &|_| None);
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn index_update_remove_keeps_maps_consistent() {
        let mut ix = JavaIndex::default();
        ix.update("/a/A.java", "class A {}");
        ix.update("/a/A.java", "class B {}");
        assert!(!ix.by_simple.contains_key("A") && ix.by_simple.contains_key("B"));
        ix.update("/a/B2.java", "class B {}");
        ix.remove("/a/A.java");
        assert_eq!(ix.by_simple["B"].len(), 1);
        ix.remove("/nope");
        ix.clear();
        assert_eq!(ix.size(), 0);
    }

    #[test]
    fn indexes_5000_files_quickly() {
        let mut ix = JavaIndex::default();
        let t0 = std::time::Instant::now();
        for i in 0..5000 {
            ix.update(&format!("/p/C{i}.java"), &format!("package p{};\nimport x.Y;\npublic class C{i} {{\n  private int a{i};\n  public void m{i}(int q) {{ if (q > 0) {{ m{i}(q - 1); }} }}\n}}\n", i % 50));
        }
        assert_eq!(ix.size(), 5000);
        assert!(t0.elapsed().as_secs() < 30, "took {:?}", t0.elapsed());
    }

    #[test]
    fn info_round_trips_the_cache_shape() {
        let info = parse_java("package a;\nimport b.C;\nclass X { int f; }");
        let v = serde_json::to_value(&info).unwrap();
        assert_eq!(v["imports"][0]["static"], false);
        assert_eq!(serde_json::from_value::<Info>(v).unwrap(), info);
    }
}
