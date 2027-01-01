//! std.regex.backtrack: the patterns that the linear engine refuses, and places in a text.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn start(files: &[(&str, &str)]) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, source) in files {
        std::fs::write(directory.path().join(name), source).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", files[0].0])
        .current_dir(directory.path())
        .output()
        .unwrap()
}
fn prints(files: &[(&str, &str)], expected: &str) {
    let output = start(files);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.replace("\r\n", "\n"), expected, "{errors}");
}

#[test]
fn patterns_look_around_and_refer_back() {
    prints(
        &[(
            "main.kes",
            r####"import std.regex.backtrack
let p := backtrack.compile("(?<=\\$)(\\d+)(?=€)?")?
print([(m.text, m.start, m.startByte, m.group(1)) for m in p.findAll("é $12 $7€")])
print(p.replace("a $1 b $22", m => f"<{m.text}>"))
print(backtrack.compile("(a")  .isError(), backtrack.compile("(\\w)\\1", ignoreCase = true)?.find("xxAab")  .isSome())
print([m.text for m in backtrack.compile("")?.findAll("añb")].length())
print([m.text for m in backtrack.compile("\\p{Lu}\\p{Ll}+")?.findAll("Ünal and Élan")])
"####,
        )],
        r####"[(12, 3, 4, Some(12)), (7, 7, 8, Some(7))]
a $<1> b $<22>
true true
4
[Ünal, Élan]
"####,
    );
}

/// A character property is incomplete until its closing brace is typed.
#[test]
fn an_incomplete_character_property_is_an_error() {
    prints(
        &[(
            "main.kes",
            r####"import std.regex.backtrack
let rx := backtrack.Patterns()
for (q in ["one\\p{", "one\\p{}", "one\\p{_}", "one\\p{space}two"]) {
    rx.problem = ""
    let id := rx.add(q)
    print(id, rx.problem)
}
"####,
        )],
        r####"-1 end pattern in group
-1 invalid character property name {}
-1 invalid character property name {_}
0 
"####,
    );
}

/// Oniguruma, which TextMate grammars are written for, gave these answers.
#[test]
fn a_highlighters_patterns_match_as_in_oniguruma() {
    let rows = include_str!("data/oniguruma.tsv");
    let source = r####"import std.fs
import std.regex.backtrack
let rx := backtrack.Patterns()
let mut wrong := 0
let mut n := 0
for (row in fs.readFile("rows.tsv")?.trim().split("\n")) {
    let parts := row.split("\t")
    let id := rx.add(parts[0])
    rx.over(parts[1] + "\n")
    let _ := rx.find(id, 0)
    let found := [f"{rx.starts[g]}-{rx.ends[g]}" for g in 0..rx.groups()].join(" ")
    n += 1
    if found != parts[2] { wrong += 1 }
}
print(n, wrong)
"####;
    prints(&[("main.kes", source), ("rows.tsv", rows)], "974 0\n");
}

#[test]
fn a_search_starts_at_a_byte_and_a_refusal_names_the_other_engine() {
    prints(
        &[(
            "main.kes",
            r####"import std.regex
let r := regex.compile("\\bb+")?
print(match r.find("ab b bb", 4) { Some(m) => (m.start, m.text), None => (0, "") }, r.find("a", 9), r.find("bb", 1))
function why(r : regex.Regex or Error) : String = match r { Error(e) => e.message(), _ => "ok" }
print(why(regex.compile("(?<=a)b"))); print(why(regex.compile("(?!a)b"))); print(why(regex.compile("(a)\\1"))); print(why(regex.compile("(?>a)")))
"####,
        )],
        r####"(5, bb) None None
regex: std.regex has no lookahead or lookbehind; std.regex.backtrack does at position 1
regex: std.regex has no lookahead or lookbehind; std.regex.backtrack does at position 1
regex: std.regex has no back references; std.regex.backtrack does at position 5
regex: only (?:...) and (?i) groups are supported at position 1
"####,
    );
}
