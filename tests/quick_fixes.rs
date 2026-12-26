//! Quick fixes for a wrong or a missing word. Each one must leave code that checks.
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

/// The errors and the quick fixes of each source, from one server.
fn ask(sources: &[String]) -> Vec<(Vec<Value>, Vec<Value>)> {
    let folder = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["serve", "--root"])
        .arg(folder.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    for (id, text) in sources.iter().enumerate() {
        for op in ["check", "actions"] {
            let request = json!({"id": id, "op": op, "path": "main.kes", "text": text});
            writeln!(input, "{request}").unwrap();
        }
    }
    drop(input);
    let output = server.wait_with_output().unwrap();
    let answers: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    answers
        .chunks(2)
        .map(|pair| (list(&pair[0]["diagnostics"]), list(&pair[1]["actions"])))
        .collect()
}

/// The source after the edits of a fix. The places are in ASCII text, so they are byte offsets.
fn apply(source: &str, fix: &Value) -> String {
    let mut edits = fix["edits"].as_array().unwrap().clone();
    edits.sort_by_key(|edit| std::cmp::Reverse(edit["start"].as_u64()));
    let mut text = source.to_owned();
    for edit in edits {
        let place = |end: &str| edit[end].as_u64().unwrap() as usize;
        text.replace_range(place("start")..place("end"), edit["text"].as_str().unwrap());
    }
    text
}

#[test]
fn a_fix_leaves_code_that_checks() {
    // The code, and what the fix makes of the part that was wrong.
    let cases = [
        ("let x := 1\nx = 2\nprint(x)\n", "let mut x := 1"),
        (
            "let total : Int := 1\ntotal += 2\nprint(total)\n",
            "let mut total : Int",
        ),
        (
            "function f() : void {\n    let mut a := 1\n    let c := 2\n    (a, c) = (c, a)\n    let _ := a + c\n}\nf()\n",
            "let mut c := 2",
        ),
        (
            "function f() : void {\n    print(1)\n}\nf()\n",
            "f() : void with Effects {",
        ),
        (
            "function f(x : Int) : void = print(x)\nf(1)\n",
            "(x : Int) : void with Effects =",
        ),
        (
            "class A {\n    public new() {}\n    public function show() : void {\n        print(1)\n    }\n}\nA().show()\n",
            "show() : void with Effects {",
        ),
        ("let s := \"abc\"\nprint(s.lenght())\n", "s.length()"),
        ("record P(width : Int)\nprint(P(1).widht)\n", "P(1).width"),
        ("let n := 3\nprint(\"a\" + n)\n", "\"a\" + n.text()"),
        ("let n := 3\nprint(n + \"a\")\n", "n.text() + \"a\""),
        ("let a := true and false\nprint(a)\n", "true && false"),
        ("let a := true or false\nprint(a)\n", "true || false"),
        ("let a := not true\nprint(a)\n", "!true"),
        ("print(7 mod 2)\n", "7 % 2"),
        (
            "let a := 3\nif a > 2 {\n    print(1)\n} elif a > 1 {\n    print(2)\n}\n",
            "} else if a > 1 {",
        ),
        ("def f(x : Int) : Int = x\nprint(f(1))\n", "function f("),
        (
            "function f(x : Int) -> Int = x\nprint(f(1))\n",
            "(x : Int) : Int",
        ),
        ("let x = 3\nprint(x)\n", "let x := 3"),
        ("var x := 3\nx = 4\nprint(x)\n", "let mut x := 3"),
        ("let x : Option[Int] := null\nprint(x)\n", ":= None"),
        ("let x := True\nprint(x)\n", ":= true"),
        (
            "record P(x : Int)\nlet p := new P(1)\nprint(p.x)\n",
            ":= P(1)",
        ),
        (
            "let xs := [1]\nfor x in xs {\n    print(x)\n}\n",
            "for (x in xs) {",
        ),
        (
            "function f(x : Int) : Int =\n    let y := x + 1\n    y * 2\n\nprint(f(1))\n",
            "Int {\n    let y := x + 1\n    y * 2\n}\n",
        ),
    ];
    let sources: Vec<String> = cases.iter().map(|case| case.0.to_owned()).collect();
    let mut fixed = vec![];
    for ((source, wanted), (errors, fixes)) in cases.iter().zip(ask(&sources)) {
        assert!(!errors.is_empty(), "{source}");
        let results: Vec<String> = fixes.iter().map(|fix| apply(source, fix)).collect();
        let result = results.iter().find(|text| text.contains(wanted));
        fixed.push(
            result
                .unwrap_or_else(|| panic!("{source}\n{errors:?}\n{fixes:?}"))
                .clone(),
        );
    }
    for (text, (errors, _)) in fixed.iter().zip(ask(&fixed)) {
        assert!(errors.is_empty(), "{text}\n{errors:?}");
    }
}

#[test]
fn a_word_that_is_wrong_for_another_reason_gets_no_such_fix() {
    let sources = [
        // A parameter takes no `mut` of this kind, and a loop gives a new value each time.
        "function f(x : Int) : Int {\n    x = 2\n    x\n}\nprint(f(1))\n",
        "let xs := [1]\nif 1 not in xs { print(1) }\n",
        "function f(x : Int) : Int\n    requires print(x)\n{\n    x\n}\n",
        "let f = x => x = 1\n",
    ]
    .map(str::to_owned);
    for (source, (errors, fixes)) in sources.iter().zip(ask(&sources)) {
        assert!(!errors.is_empty(), "{source}");
        let titles: Vec<_> = fixes.iter().map(|fix| &fix["title"]).collect();
        let wrong = [
            "Change to `!`",
            "Declare it with `let mut`",
            "Add `with Effects`",
        ];
        assert!(
            !titles.iter().any(|title| wrong.iter().any(|w| *title == w)),
            "{source}\n{titles:?}"
        );
    }
}
