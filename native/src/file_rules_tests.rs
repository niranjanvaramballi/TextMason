use super::*;
use serde_json::json;

fn glob(g: &str, t: &str) -> bool {
    editorconfig_glob(g).unwrap().is_match(t)
}
fn props(p: &[(&str, &str)]) -> Props {
    p.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}
fn configs(c: &[(&str, &str)]) -> Vec<(String, String)> {
    c.iter().map(|(d, t)| (d.to_string(), t.to_string())).collect()
}

#[test]
fn sections_are_resolved_up_to_the_root() {
    let c = configs(&[("/p/src", "[*.py]\nindent_size = 2"), ("/p", "root = true\n[*]\nindent_style = space\nindent_size = 4\nend_of_line = lf\n[*.{js,py}]\ncharset = utf-8"), ("/", "[*]\nx = y")]);
    assert_eq!(resolve_editorconfig("/p/src/a.py", &c), props(&[("indent_style", "space"), ("indent_size", "2"), ("end_of_line", "lf"), ("charset", "utf-8")]));
    assert_eq!(resolve_editorconfig(r"C:\proj\a.py", &configs(&[(r"C:\proj", "[*.py]\nindent_size = 3")])), props(&[("indent_size", "3")]));
    assert_eq!(resolve_editorconfig("/elsewhere/a.py", &configs(&[("/proj", "[*.py]\nindent_size = 3")])), props(&[("indent_size", "3")]));
}

#[test]
fn globs() {
    assert!(glob("*.{js,ts}", "src/x.ts") && glob("*.{js,ts}", "x.js") && !glob("lib/*.js", "src/lib/x.js"));
    assert!(glob("file{1..3}.txt", "file2.txt") && !glob("file{1..3}.txt", "file4.txt"));
    assert!(glob("[ab].c", "a.c") && glob("[!ab].c", "z.c") && !glob("[!ab].c", "a.c") && glob("?.c", "x.c") && glob("/abs/*.md", "abs/r.md"));
    assert!(glob("Makefile", "a/Makefile") && !glob("Makefile", "a/xMakefile"));
    assert!(glob("a[.c", "a[.c") && glob("{x", "x"));
}

#[test]
fn comments_and_bad_lines() {
    let p = parse_editorconfig("# c\nroot = true\n; c2\n[*]\nindent_style = tab ; why\n[file{1..3}.txt]\ncharset = latin1\n[/abs/*.md]\nx = y\nbad line");
    assert_eq!((p.root, p.sections.len(), p.sections[0].1["indent_style"].as_str()), (true, 3, "tab"));
}

#[test]
fn classes_match_by_name_or_path() {
    let c = json!([{ "name": "Py", "patterns": ["*.py"] }, { "name": "Mk", "patterns": ["src/Makefile"] }, { "name": "Q", "patterns": ["a.p?"] }, { "name": "none" }]);
    let name = |f: &str| match_class(f, &c, true).map(|c| c["name"].as_str().unwrap());
    assert_eq!([name(r"C:\x\Y.PY"), name("/p/src/Makefile"), name("/p/other/Makefile"), name("/p/a.pl"), name("/p/a.txt")], [Some("Py"), Some("Mk"), None, Some("Q"), None]);
    assert!(match_class("/a.py", &Value::Null, true).is_none());
    let g = json!([{ "name": "d", "patterns": ["docs/**"] }, { "name": "t", "patterns": ["**/*.ts"] }, { "name": "b", "patterns": ["*.{js,mjs}"] }, { "name": "u", "patterns": ["{x"] }]);
    let name = |f: &str, ci| match_class(f, &g, ci).map(|c| c["name"].as_str().unwrap());
    assert_eq!([name("/p/docs/a/b.md", true), name("x.ts", true), name("/a/x.mjs", true), name("/a/X.MJS", false), name("/a/x", true)], [Some("d"), Some("t"), Some("b"), None, Some("u")]);
}

#[test]
fn class_values_are_checked_and_editorconfig_wins() {
    let r = class_rules(&json!({ "tabSize": 2, "insertSpaces": false, "wordWrap": "on", "trimTrailingWhitespace": true, "eol": "CRLF", "encoding": "utf16le" }));
    assert_eq!(r, Rules { tab_size: Some(2), insert_spaces: Some(false), word_wrap: Some("on".into()), trim_trailing: Some(true), final_newline: None, eol: Some("CRLF"), encoding: Some("utf16le".into()) });
    assert_eq!(class_rules(&json!({ "tabSize": 99, "insertSpaces": "yes", "wordWrap": "bad", "eol": "CR", "encoding": "" })), Rules::default());
    let c = combine(r.clone(), &props(&[("indent_style", "space"), ("indent_size", "tab"), ("tab_width", "8"), ("end_of_line", "lf"), ("charset", "latin1"), ("insert_final_newline", "true"), ("trim_trailing_whitespace", "false")]));
    assert_eq!((c.tab_size, c.insert_spaces, c.eol, c.encoding.as_deref(), c.final_newline, c.trim_trailing), (Some(8), Some(true), Some("LF"), Some("iso88591"), Some(true), Some(true)));
    assert_eq!(combine(r.clone(), &Props::new()), r);
}

#[test]
fn rules_read_the_files_on_disk() {
    let dir = tm_core::testing::temp_dir("native-rules");
    std::fs::create_dir_all(dir.join("a")).unwrap();
    std::fs::write(dir.join(".editorconfig"), "root=true\n[*.zz]\nindent_size=3").unwrap();
    let f = dir.join("a").join("x.zz").to_string_lossy().into_owned();
    let s = json!({ "files.documentClasses": [{ "patterns": ["*.zz"], "tabSize": 5, "insertSpaces": false }] });
    let r = rules_for(&f, true, &s);
    assert_eq!((r.tab_size, r.insert_spaces), (Some(3), Some(false)));
    assert_eq!(rules_for(&f, false, &s).tab_size, Some(5));
}

#[test]
fn indentation_is_detected() {
    let d = |t: &str| detect_indentation(t.lines().map(Into::into));
    assert_eq!(d("a\n  b\n    c\n  d\ne"), Some((true, 2)));
    assert_eq!(d("a {\n    b;\n    c;\n}\n/*\n * x\n */"), Some((true, 4)));
    assert_eq!(d("a\n\tb\n\t\tc\n  d"), Some((false, 0)));
    assert_eq!((d("a\nb"), d("   \n")), (None, None));
}
