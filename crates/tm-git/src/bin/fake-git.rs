//! Plays Git for the error-path tests. What it answers is in the JSON file next to it with its name
//! (`fake-boom.json` for `fake-boom.exe`): `[{"when": [..], "out": "..", "err": "..", "code": 0}]`. The first entry with
//! a `when` text in the command line, or with none at all, is used.
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let rules = std::fs::read_to_string(std::env::current_exe().unwrap().with_extension("json")).unwrap();
    let rules: serde_json::Value = serde_json::from_str(&rules).unwrap();
    let hit = |r: &&serde_json::Value| r["when"].as_array().is_none_or(|w| w.iter().any(|t| args.contains(t.as_str().unwrap())));
    if let Some(r) = rules.as_array().unwrap().iter().find(hit) {
        print!("{}", r["out"].as_str().unwrap_or(""));
        eprint!("{}", r["err"].as_str().unwrap_or(""));
        std::process::exit(r["code"].as_i64().unwrap_or(0) as i32);
    }
}
