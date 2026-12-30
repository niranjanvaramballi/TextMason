//! SQL formatting: a new line per clause, keywords in upper case. Strings, quoted names and comments stay as they are.
use regex::Regex;
use std::sync::OnceLock;

const CLAUSES: [&str; 28] = [
    "SELECT", "FROM", "WHERE", "GROUP BY", "ORDER BY", "HAVING", "LIMIT", "OFFSET", "UNION ALL", "UNION", "EXCEPT", "INTERSECT", "INSERT INTO", "VALUES", "UPDATE", "SET", "DELETE FROM", "RETURNING",
    "WITH", "LEFT OUTER JOIN", "RIGHT OUTER JOIN", "FULL OUTER JOIN", "LEFT JOIN", "RIGHT JOIN", "INNER JOIN", "FULL JOIN", "CROSS JOIN", "JOIN",
];
const KEYWORDS: &str = " select from where group by order having limit offset union all except intersect insert into values update set delete returning with left right full outer inner cross join on and or not null is in exists between like as distinct case when then else end asc desc create table view index drop alter add primary key foreign references default unique check count sum avg min max coalesce cast ";
const FUNCTIONS: [&str; 7] = ["count", "sum", "avg", "min", "max", "coalesce", "cast"];

pub fn tokens(sql: &str) -> Vec<&str> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(concat!(
            r"--[^\n]*|/\*(?s:.*?)\*/|'(?:[^']|'')*'?|",
            r#""(?:[^"]|"")*"?|`[^`]*`?|\[[^\]]*\]?|\s+|::|[$:@][\w$]+|0x[0-9a-fA-F]+|\d[\w.]*|[A-Za-z_][\w$]*|<>|!=|<=|>=|\|\||."#
        ))
        .ok()
    });
    re.as_ref().map_or_else(Vec::new, |re| re.find_iter(sql).map(|m| m.as_str()).collect())
}

fn is_word(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}
fn is_keyword(t: &str) -> bool {
    is_word(t) && KEYWORDS.contains(&format!(" {} ", t.to_lowercase()))
}

struct Out {
    lines: Vec<String>,
    line: String,
    depth: usize,
    indent: String,
}

impl Out {
    fn new_line(&mut self, extra: usize) {
        if !self.line.trim().is_empty() {
            self.lines.push(self.line.trim_end().to_string());
        }
        self.line = self.indent.repeat(self.depth + extra);
    }
    /// Take back the blank after the last token, for text that follows it directly.
    fn close_up(&mut self) {
        if self.line.ends_with(' ') {
            self.line.pop();
        }
    }
}

pub fn format(sql: &str, indent: &str, uppercase: bool) -> String {
    let toks: Vec<&str> = tokens(sql).into_iter().filter(|t| !t.trim().is_empty()).collect();
    let mut o = Out { lines: vec![], line: String::new(), depth: 0, indent: indent.to_string() };
    let (mut clause, mut subqueries) = ("", vec![]);
    let mut n = 0;
    while n < toks.len() {
        let t = toks[n];
        n += 1;
        let up = t.to_uppercase();
        let found = CLAUSES.iter().find(|c| c.split(' ').enumerate().all(|(k, w)| toks.get(n - 1 + k).is_some_and(|x| x.eq_ignore_ascii_case(w))));
        if let Some(c) = found {
            let words = c.split(' ').count();
            o.new_line(0);
            o.line.push_str(&if uppercase { c.to_string() } else { toks[n - 1..n - 1 + words].join(" ") });
            o.line.push(' ');
            clause = c;
            n += words - 1;
            continue;
        }
        match up.as_str() {
            "AND" | "OR" => {
                if clause == "WHERE" || clause == "HAVING" || clause.ends_with("JOIN") {
                    o.new_line(1);
                }
                o.line.push_str(if uppercase { &up } else { t });
                o.line.push(' ');
            }
            "(" => {
                let before = n.checked_sub(2).map_or("", |i| toks[i]);
                if clause != "INSERT INTO" && is_word(before) && (!is_keyword(before) || FUNCTIONS.contains(&before.to_lowercase().as_str())) {
                    o.close_up();
                }
                let sub = toks.get(n).is_some_and(|x| x.eq_ignore_ascii_case("select") || x.eq_ignore_ascii_case("with"));
                subqueries.push(sub);
                o.line.push('(');
                o.depth += usize::from(sub);
            }
            ")" => {
                if subqueries.pop() == Some(true) {
                    o.depth -= 1;
                    o.new_line(0);
                }
                o.close_up();
                o.line.push_str(") ");
            }
            "," => {
                o.close_up();
                o.line.push(',');
                if matches!(clause, "SELECT" | "GROUP BY" | "ORDER BY" | "SET") { o.new_line(1) } else { o.line.push(' ') }
            }
            ";" => {
                o.close_up();
                o.line.push(';');
                o.new_line(0);
                o.lines.push(String::new());
                clause = "";
            }
            "." | "::" => {
                o.close_up();
                o.line.push_str(t);
            }
            // a line comment ends the line; what follows starts where the comment's line did
            _ if t.starts_with("--") => {
                let lead = " ".repeat(o.line.len() - o.line.trim_start_matches(' ').len());
                o.line.push_str(t);
                o.new_line(0);
                o.line = lead;
            }
            _ => {
                o.line.push_str(if uppercase && is_keyword(t) { &up } else { t });
                o.line.push(' ');
            }
        }
    }
    o.new_line(0);
    while o.lines.last().is_some_and(String::is_empty) {
        o.lines.pop();
    }
    o.lines.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(s: &str) -> String {
        format(s, "  ", true)
    }

    #[test]
    fn clauses_conditions_and_subqueries() {
        assert_eq!(
            f("select a.id, count(*), foo(x) from t a left join u b on a.id=b.id and b.x>1 where a.y = 'it''s' or a.z in (select id from w) group by a.id order by 1 desc limit 5; delete from t where id=1"),
            "SELECT a.id,\n  COUNT(*),\n  foo(x)\nFROM t a\nLEFT JOIN u b ON a.id = b.id\n  AND b.x > 1\nWHERE a.y = 'it''s'\n  OR a.z IN (\n  SELECT id\n  FROM w\n)\nGROUP BY a.id\nORDER BY 1 DESC\nLIMIT 5;\n\nDELETE FROM t\nWHERE id = 1\n"
        );
        assert_eq!(format("select x -- note\nfrom t", "    ", false), "select x -- note\nfrom t\n");
        assert_eq!(f("update t set a = 1, b = 2"), "UPDATE t\nSET a = 1,\n  b = 2\n");
        assert_eq!(f("insert into t (a, b) values (1, 2)"), "INSERT INTO t (a, b)\nVALUES (1, 2)\n");
        assert_eq!(f("select a and b"), "SELECT a AND b\n");
        assert_eq!(f(""), "\n");
        assert_eq!(f(")"), ")\n");
    }

    #[test]
    fn comments_placeholders_numbers_and_casts_stay_whole() {
        assert_eq!(
            f("select a, -- pick\n b from t where a=$1 and b=:name and c=@v and d=1e5 and e=0x1F and f::int = 2"),
            "SELECT a,\n  -- pick\n  b\nFROM t\nWHERE a = $1\n  AND b = :name\n  AND c = @v\n  AND d = 1e5\n  AND e = 0x1F\n  AND f::int = 2\n"
        );
        assert_eq!(f("select f(a, -- c\n b) from t"), "SELECT f(a,\n  -- c\n  b)\nFROM t\n");
        assert_eq!(tokens("a /* c */ \"q\""), ["a", " ", "/* c */", " ", "\"q\""]);
        assert!(tokens("").is_empty());
    }
}
