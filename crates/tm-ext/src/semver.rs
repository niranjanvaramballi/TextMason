//! Semantic versions and the npm-style ranges used by `engines.textmason`.
use regex::Regex;
use std::cmp::Ordering;
use std::sync::LazyLock;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Semver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Vec<String>,
}

static SEMVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?([0-9]+)\.([0-9]+)\.([0-9]+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$").expect("static pattern")
});
static PARTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v?([0-9]+|[xX*])(?:\.([0-9]+|[xX*]))?(?:\.([0-9]+|[xX*]))?(?:-([0-9A-Za-z.-]+))?$").expect("static pattern")
});
static OP_SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\^|~|>=|<=|>|<|=)\s+").expect("static pattern"));

pub fn parse_semver(v: &str) -> Option<Semver> {
    let m = SEMVER.captures(v.trim())?;
    Some(Semver {
        major: m[1].parse().ok()?,
        minor: m[2].parse().ok()?,
        patch: m[3].parse().ok()?,
        pre: m.get(4).map_or(vec![], |p| p.as_str().split('.').map(String::from).collect()),
    })
}

fn is_num(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Numeric identifiers compare by value without overflowing: fewer digits (after leading zeros) is smaller.
fn cmp_numeric(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.trim_start_matches('0'), b.trim_start_matches('0'));
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn compare_pre(a: &[String], b: &[String]) -> Ordering {
    // a release sorts after its pre-releases
    if a.is_empty() || b.is_empty() {
        return match (a.is_empty(), b.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            _ => Ordering::Less,
        };
    }
    for i in 0..a.len().max(b.len()) {
        let (Some(x), Some(y)) = (a.get(i), b.get(i)) else {
            return if a.get(i).is_none() { Ordering::Less } else { Ordering::Greater };
        };
        let (nx, ny) = (is_num(x), is_num(y));
        let o = if nx && ny {
            cmp_numeric(x, y)
        } else if nx != ny {
            if nx { Ordering::Less } else { Ordering::Greater }
        } else {
            x.cmp(y)
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

pub fn compare_semver(a: &Semver, b: &Semver) -> Ordering {
    a.major
        .cmp(&b.major)
        .then(a.minor.cmp(&b.minor))
        .then(a.patch.cmp(&b.patch))
        .then_with(|| compare_pre(&a.pre, &b.pre))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Ge,
    Le,
    Gt,
    Lt,
    Eq,
}

pub type Comparator = (Op, Semver);

fn ver(major: u64, minor: u64, patch: u64, pre: Vec<String>) -> Semver {
    Semver { major, minor, patch, pre }
}

/// One range token as comparators; `None` when the token is not understood.
fn comparators(token: &str) -> Option<Vec<Comparator>> {
    if token == "*" || token == "x" || token == "X" {
        return Some(vec![]);
    }
    let (op, rest) = ["^", "~", ">=", "<=", ">", "<", "="].iter().find_map(|o| token.strip_prefix(o).map(|r| (*o, r))).unwrap_or(("", token));
    let p = PARTIAL.captures(rest)?;
    // a number that does not fit in 64 bits is not a version anyone published
    let part = |i: usize| -> Result<Option<u64>, ()> {
        match p.get(i).map(|m| m.as_str()) {
            None => Ok(None),
            Some(s) if s == "x" || s == "X" || s == "*" => Ok(None),
            Some(s) => s.parse().map(Some).map_err(|_| ()),
        }
    };
    let (maj, min, pat) = (part(1).ok()?, part(2).ok()?, part(3).ok()?);
    let pre: Vec<String> = p.get(4).map_or(vec![], |m| m.as_str().split('.').map(String::from).collect());
    let Some(maj) = maj else {
        return Some(if op == "<" || op == ">" { vec![(Op::Lt, ver(0, 0, 0, vec![]))] } else { vec![] });
    };
    let lo = ver(maj, min.unwrap_or(0), pat.unwrap_or(0), pre);
    let upper = match (min, pat) {
        (None, _) => Some(ver(maj + 1, 0, 0, vec![])),
        (Some(mi), None) => Some(ver(maj, mi + 1, 0, vec![])),
        _ => None,
    };
    Some(match op {
        "^" => {
            let hi = match (min, pat) {
                _ if maj > 0 || min.is_none() => ver(maj + 1, 0, 0, vec![]),
                (Some(mi), _) if mi > 0 => ver(0, mi + 1, 0, vec![]),
                (Some(mi), None) => ver(0, mi + 1, 0, vec![]),
                (_, pa) => ver(0, 0, pa.unwrap_or(0) + 1, vec![]),
            };
            vec![(Op::Ge, lo), (Op::Lt, hi)]
        }
        "~" => vec![(Op::Ge, lo), (Op::Lt, if min.is_none() { ver(maj + 1, 0, 0, vec![]) } else { ver(maj, min.unwrap_or(0) + 1, 0, vec![]) })],
        "" | "=" => match upper {
            Some(u) => vec![(Op::Ge, lo), (Op::Lt, u)],
            None => vec![(Op::Eq, lo)],
        },
        ">" => match upper {
            Some(u) => vec![(Op::Ge, u)],
            None => vec![(Op::Gt, lo)],
        },
        "<=" => match upper {
            Some(u) => vec![(Op::Lt, u)],
            None => vec![(Op::Le, lo)],
        },
        ">=" => vec![(Op::Ge, lo)],
        _ => vec![(Op::Lt, lo)],
    })
}

/// A range is a union (`||`) of sets whose comparators must all hold. `None` for blank or malformed ranges.
pub fn parse_range(range: &str) -> Option<Vec<Vec<Comparator>>> {
    if range.trim().is_empty() {
        return None;
    }
    let mut sets = vec![];
    for part in range.split("||") {
        let joined = OP_SPACE.replace_all(part.trim(), "$1");
        let tokens: Vec<&str> = joined.split_whitespace().collect();
        let mut set = vec![];
        for t in if tokens.is_empty() { vec!["*"] } else { tokens } {
            set.extend(comparators(t)?);
        }
        sets.push(set);
    }
    Some(sets)
}

fn holds(op: Op, c: Ordering) -> bool {
    match op {
        Op::Ge => c != Ordering::Less,
        Op::Le => c != Ordering::Greater,
        Op::Gt => c == Ordering::Greater,
        Op::Lt => c == Ordering::Less,
        Op::Eq => c == Ordering::Equal,
    }
}

pub fn satisfies(version: &str, range: &str) -> bool {
    let (Some(v), Some(sets)) = (parse_semver(version), parse_range(range)) else { return false };
    sets.iter().any(|set| set.iter().all(|(op, w)| holds(*op, compare_semver(&v, w))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmp(a: &str, b: &str) -> Ordering {
        compare_semver(&parse_semver(a).unwrap(), &parse_semver(b).unwrap())
    }

    #[test]
    fn parse_and_compare_with_prerelease_ordering() {
        let v = parse_semver("v1.2.3-beta.1+build").unwrap();
        assert_eq!((v.major, v.minor, v.patch, v.pre.clone()), (1, 2, 3, vec!["beta".to_string(), "1".to_string()]));
        assert!(parse_semver("1.2").is_none() && parse_semver("").is_none() && parse_semver("99999999999999999999.0.0").is_none());
        assert_eq!(parse_semver(" 1.0.0 ").unwrap().major, 1);
        for (a, b, o) in [
            ("1.2.3", "1.2.4", Ordering::Less), ("2.0.0", "1.9.9", Ordering::Greater), ("1.0.0", "1.0.0", Ordering::Equal),
            ("1.0.0-alpha", "1.0.0", Ordering::Less), ("1.0.0", "1.0.0-rc.1", Ordering::Greater),
            ("1.0.0-alpha", "1.0.0-alpha.1", Ordering::Less), ("1.0.0-alpha.1", "1.0.0-alpha", Ordering::Greater),
            ("1.0.0-2", "1.0.0-10", Ordering::Less), ("1.0.0-1", "1.0.0-a", Ordering::Less), ("1.0.0-b", "1.0.0-1", Ordering::Greater),
            ("1.0.0-b", "1.0.0-a", Ordering::Greater), ("1.0.0-a.1", "1.0.0-a.1", Ordering::Equal), ("1.0.0-007", "1.0.0-7", Ordering::Equal),
        ] {
            assert_eq!(cmp(a, b), o, "{a} vs {b}");
        }
    }

    #[test]
    fn ranges_caret_tilde_x_comparators_unions() {
        let yes = [
            ("0.1.0", "^0.1.0"), ("0.1.9", "^0.1"), ("1.9.0", "^1.2.3"), ("0.0.3", "^0.0.3"), ("0.5.0", "^0"), ("1.2.9", "~1.2.3"), ("1.9.0", "~1"),
            ("1.2.7", "1.2.x"), ("1.7.0", "1.x"), ("5.0.0", "*"), ("5.0.0", "x"), ("1.4.0", ">=1.2 <2"), ("1.0.0", ">= 1.0.0"), ("2.0.0", "1.x || 2.x"),
            ("1.2.3", "=1.2.3"), ("1.2.3", "1.2.3"), ("1.2.3", "<=1.2.3"), ("1.3.0", ">1.2"), ("1.2.4", ">1.2.3"), ("1.2.9", "<=1.2"), ("0.9.0", "<1"),
            ("1.0.0", ">=1.0.0-beta"), ("3.0.0", ">=1 || <0"), ("0.0.5", "^0.0"),
        ];
        for (v, r) in yes {
            assert!(satisfies(v, r), "{v} {r}");
        }
        let no = [
            ("0.2.0", "^0.1.0"), ("0.0.4", "^0.0.3"), ("2.0.0", "^1.2.3"), ("1.3.0", "~1.2.3"), ("1.0.0-beta", "^1.0.0"), ("1.3.0", "1.2.x"), ("1.2.4", "1.2.3"),
            ("1.3.0", "<=1.2"), ("1.2.0", ">1.2"), ("1.0.0", "<1"), ("1.0.0", "<x"), ("1.0.0", "garbage"), ("nope", "*"), ("1.0.0", "^99999999999999999999.0.0"),
        ];
        for (v, r) in no {
            assert!(!satisfies(v, r), "{v} {r}");
        }
        assert!(parse_range("").is_none() && parse_range("   ").is_none());
        assert_eq!(parse_range("1.x ||").unwrap().len(), 2);
        assert!(parse_range("1.x ||").unwrap()[1].is_empty());
        assert_eq!(parse_range("1.x").unwrap()[0], vec![(Op::Ge, ver(1, 0, 0, vec![])), (Op::Lt, ver(2, 0, 0, vec![]))]);
    }
}
