//! XML: pretty printing, checking (the well-formedness subset of XML 1.0) and conversion to and from JSON.
use super::json::{line_col, Json, Problem};

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(String),
    Element(Element),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

fn problem<T>(message: impl Into<String>, at: usize) -> Result<T, Problem> {
    Err(Problem { message: message.into(), at })
}

fn is_name_char(c: char, first: bool) -> bool {
    c.is_alphabetic() || c == '_' || c == ':' || (!first && (c.is_numeric() || matches!(c, '.' | '-' | '\u{b7}')))
}

/// Length in bytes of the name at the start of `s`.
fn name_len(s: &str) -> usize {
    s.char_indices().find(|(i, c)| !is_name_char(*c, *i == 0)).map_or(s.len(), |(i, _)| i)
}

fn decode_entities(s: &str, at: usize) -> Result<String, Problem> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let end = rest.find(';').unwrap_or(0);
        let name = &rest[..end];
        let numeric = name.strip_prefix('#');
        let word = |n: &str| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !word(numeric.unwrap_or(name)) {
            return problem("Unescaped \"&\" (use &amp;)", at);
        }
        out.push(match numeric {
            Some(n) => {
                let (digits, radix) = n.strip_prefix('x').map_or((n, 10), |h| (h, 16));
                let Ok(cp) = u32::from_str_radix(digits, radix) else { return problem(if digits.chars().all(|c| c.is_digit(radix)) { format!("Invalid character reference &{name};") } else { "Unescaped \"&\" (use &amp;)".into() }, at) };
                match char::from_u32(cp).filter(|c| *c != '\0') {
                    Some(c) => c,
                    None => return problem(format!("Invalid character reference &{name};"), at),
                }
            }
            None => match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => return problem(format!("Unknown entity &{name};"), at),
            },
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn parse(text: &str) -> Result<Element, Problem> {
    // the document itself is the bottom of the stack
    let mut stack = vec![Element::default()];
    let mut i = if text.starts_with('\u{feff}') { '\u{feff}'.len_utf8() } else { 0 };
    let find = |what: &str, from: usize| text.get(from..).and_then(|t| t.find(what)).map(|k| from + k);
    while i < text.len() {
        let here = &text[i..];
        let outside = stack.len() == 1;
        let Some(top) = stack.last_mut() else { break };
        if !here.starts_with('<') {
            let end = find("<", i).unwrap_or(text.len());
            let raw = &text[i..end];
            if !outside {
                top.children.push(Node::Text(decode_entities(raw, i)?));
            } else if !raw.trim().is_empty() {
                return problem("Text outside the root element", i);
            }
            i = end;
        } else if here.starts_with("<!--") {
            let Some(j) = find("-->", i + 4) else { return problem("Unterminated comment", i) };
            i = j + 3;
        } else if here.starts_with("<![CDATA[") {
            let Some(j) = find("]]>", i) else { return problem("Unterminated CDATA section", i) };
            if outside {
                return problem("CDATA outside the root element", i);
            }
            top.children.push(Node::Text(text[i + 9..j].to_string()));
            i = j + 3;
        } else if here.starts_with("<?") {
            let Some(j) = find("?>", i) else { return problem("Unterminated processing instruction", i) };
            i = j + 2;
        } else if here.starts_with("<!") {
            // DOCTYPE, possibly with declarations of its own in [ ... ]
            let (mut depth, mut quote, mut end) = (0i32, None, None);
            for (k, c) in here.char_indices().skip(2) {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, '"' | '\'') => quote = Some(c),
                    (None, '[') => depth += 1,
                    (None, ']') => depth -= 1,
                    (None, '>') if depth <= 0 => {
                        end = Some(i + k + 1);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(end) = end else { return problem("Unterminated declaration", i) };
            i = end;
        } else if here.starts_with("</") {
            let name = &here[2..2 + name_len(&here[2..])];
            if name.is_empty() {
                return problem("Malformed closing tag", i);
            }
            if outside || top.name != name {
                let open = if outside { "any open element".to_string() } else { format!("<{}>", top.name) };
                return problem(format!("Closing tag </{name}> does not match {open}"), i);
            }
            let Some(j) = find(">", i).filter(|j| text[i + 2 + name.len()..*j].trim().is_empty()) else { return problem("Malformed closing tag", i) };
            if let Some(done) = stack.pop() {
                stack.last_mut().into_iter().for_each(|p| p.children.push(Node::Element(done.clone())));
            }
            i = j + 1;
        } else {
            let name = &here[1..1 + name_len(&here[1..])];
            if name.is_empty() {
                return problem("Malformed start tag", i);
            }
            if outside && !top.children.is_empty() {
                return problem("Only one root element is allowed", i);
            }
            let mut node = Element { name: name.to_string(), ..Element::default() };
            let mut p = i + 1 + name.len();
            let closed = loop {
                let blanks = text[p..].len() - text[p..].trim_start().len();
                p += blanks;
                let rest = &text[p..];
                if rest.starts_with("/>") {
                    p += 2;
                    break true;
                }
                if rest.starts_with('>') {
                    p += 1;
                    break false;
                }
                if rest.is_empty() {
                    return problem(format!("Unterminated start tag <{name}>"), i);
                }
                let Some((attr, raw, len)) = attribute(rest).filter(|_| blanks > 0) else { return problem(format!("Malformed attribute in <{name}>"), p) };
                if node.attrs.iter().any(|(a, _)| a == attr) {
                    return problem(format!("Duplicate attribute \"{attr}\""), p);
                }
                node.attrs.push((attr.to_string(), decode_entities(raw, p)?));
                p += len;
            };
            if closed { top.children.push(Node::Element(node)) } else { stack.push(node) }
            i = p;
        }
    }
    if stack.len() > 1 {
        return problem(format!("Element <{}> is not closed", stack[stack.len() - 1].name), text.len());
    }
    match stack.pop().and_then(|d| d.children.into_iter().next()) {
        Some(Node::Element(root)) => Ok(root),
        _ => problem("No root element", 0),
    }
}

/// `name="value"` at the start of `s`: the name, the text between the quotes and the length of it all.
fn attribute(s: &str) -> Option<(&str, &str, usize)> {
    let name = &s[..name_len(s)];
    let rest = s[name.len()..].trim_start().strip_prefix('=')?.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let value = &rest[1..];
    let end = value.find([quote, '<']).filter(|e| value[*e..].starts_with(quote))?;
    (!name.is_empty()).then(|| (name, &value[..end], s.len() - value.len() + end + 1))
}

/// Why the text is not well-formed XML, with 1-based line and column.
pub fn check(text: &str) -> Result<(), (String, usize, usize)> {
    parse(text).map(|_| ()).map_err(|p| {
        let (l, c) = line_col(text, p.at);
        (p.message, l, c)
    })
}

/// Attributes become "@name", text beside elements "#text", and repeated elements a list.
pub fn to_json(text: &str, indent: usize) -> Result<String, String> {
    let root = parse(text).map_err(|p| {
        let (l, c) = line_col(text, p.at);
        format!("{} (line {l}, column {c})", p.message)
    })?;
    Ok(Json::Map(vec![Json::entry(&root.name, element_json(&root, 0)?)]).print(indent))
}

fn element_json(e: &Element, depth: usize) -> Result<Json, String> {
    if depth > 500 {
        return Err("XML is nested too deeply to convert (more than 500 levels)".into());
    }
    let text: String = e.children.iter().filter_map(|c| if let Node::Text(t) = c { Some(t.as_str()) } else { None }).collect();
    let kids: Vec<&Element> = e.children.iter().filter_map(|c| if let Node::Element(k) = c { Some(k) } else { None }).collect();
    if kids.is_empty() && e.attrs.is_empty() {
        return Ok(Json::string(text.trim()));
    }
    let mut out: Vec<(String, String, Json)> = e.attrs.iter().map(|(k, v)| Json::entry(&format!("@{k}"), Json::string(v))).collect();
    for (i, k) in kids.iter().enumerate() {
        // a repeated element was put into the list of the first one
        if kids[..i].iter().any(|x| x.name == k.name) {
            continue;
        }
        let mut same = kids[i..].iter().filter(|x| x.name == k.name).map(|x| element_json(x, depth + 1)).collect::<Result<Vec<_>, _>>()?;
        let v = if same.len() == 1 { same.remove(0) } else { Json::List(same) };
        out.push(Json::entry(&k.name, v));
    }
    if !text.trim().is_empty() {
        out.push(Json::entry("#text", Json::string(text.trim())));
    }
    Ok(Json::Map(out))
}

fn escape(s: &str, attr: bool) -> String {
    let s = s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    if attr { s.replace('"', "&quot;") } else { s }
}

fn safe_name(k: &str) -> String {
    let n: String = k.chars().map(|c| if c.is_alphanumeric() || matches!(c, '.' | '_' | ':' | '-') { c } else { '_' }).collect();
    if n.chars().next().is_some_and(|c| is_name_char(c, true)) { n } else { format!("_{n}") }
}

/// A single member at the top becomes the root element; anything else is wrapped in `<root>`.
pub fn from_json(text: &str, indent: &str) -> Result<String, String> {
    let value = super::json::parse(text).map_err(|p| {
        let (l, c) = p.line_col(text);
        format!("{} (line {l}, column {c})", p.message)
    })?;
    let body = match value {
        Json::Map(m) if m.len() == 1 && !matches!(m[0].2, Json::List(_)) => element_xml(&m[0].1, &m[0].2, 0, indent),
        Json::List(l) => element_xml("root", &Json::Map(vec![Json::entry("item", Json::List(l))]), 0, indent),
        v => element_xml("root", &v, 0, indent),
    };
    Ok(format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n{body}\n"))
}

fn element_xml(name: &str, v: &Json, depth: usize, indent: &str) -> String {
    let (pad, tag) = (indent.repeat(depth), safe_name(name));
    match v {
        Json::List(l) => l.iter().map(|x| element_xml(name, x, depth, indent)).collect::<Vec<_>>().join("\n"),
        Json::Raw(_) => format!("{pad}<{tag}>{}</{tag}>", escape(&v.plain(), false)),
        Json::Map(m) => {
            let attrs: String = m.iter().filter_map(|(_, k, x)| Some(format!(" {}=\"{}\"", safe_name(k.strip_prefix('@')?), escape(&x.plain(), true)))).collect();
            let text = m.iter().find(|(_, k, _)| k == "#text").map_or(String::new(), |(_, _, x)| escape(&x.plain(), false));
            let kids: Vec<String> = m.iter().filter(|(_, k, _)| !k.starts_with('@') && k != "#text").map(|(_, k, x)| element_xml(k, x, depth + 1, indent)).collect();
            if kids.is_empty() {
                return if text.is_empty() { format!("{pad}<{tag}{attrs}/>") } else { format!("{pad}<{tag}{attrs}>{text}</{tag}>") };
            }
            let text = if text.is_empty() { text } else { format!("\n{pad}{indent}{text}") };
            format!("{pad}<{tag}{attrs}>{text}\n{}\n{pad}</{tag}>", kids.join("\n"))
        }
    }
}

/// One element per line; an element that only holds text stays on its line.
pub fn pretty(xml: &str, indent: &str) -> String {
    let tokens = tokens(xml.trim());
    let (mut out, mut depth) = (vec![], 0usize);
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let opens = t.starts_with('<') && !t.starts_with("<!") && !t.starts_with("<?") && !t.ends_with("/>");
        if t.starts_with("</") {
            depth = depth.saturating_sub(1);
            out.push(format!("{}{t}", indent.repeat(depth)));
        } else if opens {
            let inline = tokens.get(i + 1).filter(|n| !n.starts_with('<')).zip(tokens.get(i + 2).filter(|n| n.starts_with("</")));
            if let Some((text, close)) = inline {
                out.push(format!("{}{t}{text}{close}", indent.repeat(depth)));
                i += 2;
            } else {
                out.push(format!("{}{t}", indent.repeat(depth)));
                depth += 1;
            }
        } else {
            out.push(format!("{}{}", indent.repeat(depth), t.trim()));
        }
        i += 1;
    }
    out.join("\n")
}

/// Tags and the text between them, without blank text. Comments and CDATA sections are one token each.
fn tokens(xml: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = xml;
    while !rest.is_empty() {
        let end = if !rest.starts_with('<') {
            rest.find('<').unwrap_or(rest.len())
        } else {
            let close = if rest.starts_with("<!--") { "-->" } else if rest.starts_with("<![CDATA[") { "]]>" } else { ">" };
            rest.find(close).map_or(rest.len(), |i| i + close.len())
        };
        let (t, more) = rest.split_at(end);
        if !t.trim().is_empty() {
            out.push(t);
        }
        rest = more;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pretty_printing() {
        assert_eq!(pretty("<a><b>x</b><c/></a>", "  "), "<a>\n  <b>x</b>\n  <c/>\n</a>");
        assert_eq!(pretty("<?xml version=\"1.0\"?><a><!-- c --><b x=\"1\">t</b></a>", "  "), "<?xml version=\"1.0\"?>\n<a>\n  <!-- c -->\n  <b x=\"1\">t</b>\n</a>");
        assert_eq!(pretty("<a>\n\n<b/>\n<!-- <x> -->\n</a>", "\t"), "<a>\n\t<b/>\n\t<!-- <x> -->\n</a>");
        assert_eq!(pretty("", "  "), "");
    }

    #[test]
    fn parsing() {
        let r = parse("\u{feff}<?xml version=\"1.0\"?><!DOCTYPE r><!-- c --><r a=\"1\" b='&lt;x&gt;'><k>&#65;&#x42;&amp;</k><e/><![CDATA[<raw>]]></r>  ").unwrap();
        assert_eq!((r.name.as_str(), r.attrs.as_slice()), ("r", &[("a".to_string(), "1".to_string()), ("b".to_string(), "<x>".to_string())][..]));
        assert!(matches!(&r.children[0], Node::Element(k) if k.children == [Node::Text("AB&".into())]));
        assert!(matches!(&r.children[1], Node::Element(e) if e.name == "e"));
        assert_eq!(r.children[2], Node::Text("<raw>".into()));
        assert!(check("<café a=\"1\"><名/></café>").is_ok());
        assert!(check("<!DOCTYPE a [<!ELEMENT a (#PCDATA)> <!ENTITY x \"y>z\">]><a/>").is_ok());
    }

    #[test]
    fn errors() {
        for (xml, wanted) in [
            ("<a><b></a>", "does not match <b>"),
            ("</a>", "does not match any open element"),
            ("<a>", "not closed"),
            ("", "No root"),
            ("<a/><b/>", "Only one root"),
            ("x<a/>", "Text outside"),
            ("<a><!-- x</a>", "Unterminated comment"),
            ("<a><![CDATA[x</a>", "Unterminated CDATA"),
            ("<![CDATA[x]]><a/>", "CDATA outside"),
            ("<?xml <a/>", "processing instruction"),
            ("<!DOCTYPE", "Unterminated declaration"),
            ("<!DOCTYPE a [<!ELEMENT a>", "Unterminated declaration"),
            ("<a></a b>", "Malformed closing tag"),
            ("<a></ >", "Malformed closing tag"),
            ("<a></a", "Malformed closing tag"),
            ("< a/>", "Malformed start tag"),
            ("<a", "Unterminated start tag"),
            ("<a x=1/>", "Malformed attribute"),
            ("<a x=\"1\"y=\"2\"/>", "Malformed attribute"),
            ("<a x=\"1\" x=\"2\"/>", "Duplicate attribute"),
            ("<a>&bogus;</a>", "Unknown entity"),
            ("<a>A & B</a>", "Unescaped"),
            ("<a>&#0;</a>", "Invalid character reference"),
            ("<a>&#x99999999999;</a>", "Invalid character reference"),
        ] {
            let e = check(xml).unwrap_err();
            assert!(e.0.contains(wanted), "{xml}: {e:?}");
        }
        assert_eq!(check("<a>\n  <b>\n</a>").unwrap_err(), ("Closing tag </a> does not match <b>".into(), 3, 1));
        assert_eq!(check("<a>\n&#x110000;</a>").unwrap_err().1, 1);
    }

    #[test]
    fn to_json_and_back() {
        let j = to_json("<r id=\"1\"><i>a</i><i>b</i><i>c</i><n x=\"y\">t</n><e/>tail</r>", 0).unwrap();
        assert_eq!(j, r##"{"r":{"@id":"1","i":["a","b","c"],"n":{"@x":"y","#text":"t"},"e":"","#text":"tail"}}"##);
        assert_eq!(to_json("<a>x</a>", 0).unwrap(), r#"{"a":"x"}"#);
        assert_eq!(to_json("<a><constructor>1</constructor><__proto__>2</__proto__><x>1</x><x>2</x></a>", 0).unwrap(), r#"{"a":{"constructor":"1","__proto__":"2","x":["1","2"]}}"#);
        assert!(to_json(&format!("{}{}", "<a>".repeat(600), "</a>".repeat(600)), 0).unwrap_err().contains("nested too deeply"));

        let x = |t: &str| from_json(t, "  ").unwrap();
        let full = x(r##"{"r":{"@id":"1 & 2","i":["a","b"],"n":{"#text":"<t>","k":null},"e":{},"v":true}}"##);
        for part in ["<r id=\"1 &amp; 2\">", "<i>a</i>\n  <i>b</i>", "&lt;t&gt;", "<k></k>", "<e/>", "<v>true</v>"] {
            assert!(full.contains(part), "{part} in {full}");
        }
        assert!(x("[1,2]").contains("<root>\n  <item>1</item>\n  <item>2</item>\n</root>"));
        assert!(x(r#"{"a":1,"b":2}"#).contains("<root>\n  <a>1</a>\n  <b>2</b>"));
        assert!(x(r#"{"bad key":1,"9x":2}"#).contains("<bad_key>1</bad_key>\n  <_9x>2</_9x>"));
        assert!(x("\"str\"").contains("<root>str</root>"));
        assert!(x(r#"{"a":[1]}"#).contains("<root>\n  <a>1</a>"));
        assert!(x(r#"{"n":{"@k":"v"}}"#).contains("<n k=\"v\"/>"));
        assert!(x("{\"名\":1}").contains("<名>1</名>"));
        assert!(from_json("{", "  ").is_err());
    }
}
