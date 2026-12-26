//! What an error says to a reader who knows another language: the hint names a form that Kestrel
//! has, and the quick fix turns the line into a program that compiles.
use kestrel::{modules::check_path, native::TemporaryDirectory};
use std::{fs, process::Command};

/// The code and the hint of each error in a file.
fn errors(source: &str) -> Vec<(String, String)> {
    let folder = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = folder.path().join("main.kes");
    fs::write(&file, source).unwrap();
    let project = check_path(&file, folder.path()).unwrap();
    let modules = project.modules.iter();
    modules
        .flat_map(|module| &module.checked.diagnostics)
        .map(|found| (found.code.into(), found.hint.clone().unwrap_or_default()))
        .collect()
}

/// Checks that a file has one error, and that its hint holds the words given.
fn hints(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let found = errors(source);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        assert!(found[0].1.contains(expected), "{source}\n{found:#?}");
    }
}

/// Every form that a hint suggests stands in this program, so it must compile and run.
#[test]
fn the_suggested_forms_compile_and_run() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/testdata/language/familiar.kes"
    );
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", path])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let printed = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(lines[1], "[0, 3, 1, 2, 4]");
    assert!(lines.contains(&"12 012 144 3.46 3"), "{printed}");
}

#[test]
fn a_form_from_another_language_names_the_kestrel_form() {
    hints(&[
        ("let x := 'abc'\n", "`\"abc\"`"),
        ("# a comment\nprint(1)\n", "`//`"),
        ("let n := 1\nprint(`a ${n}`)\n", "`f\"a {n}\"`"),
        ("let mut n = 3\n", "`:=`"),
        ("print(true and false)\n", "`&&`"),
        ("while true: print(1)\n", "`if test { print(1) }`"),
        ("if true then print(1)\n", "`if test { ... }`"),
        ("print(1 < 2 < 3)\n", "`a < b && b < c`"),
        (
            "from std.math import sqrt\n",
            "`import std.math.{sqrt, PI}`",
        ),
        (
            "for ((i, x) in [\"a\"]) {\n    print(x)\n}\n",
            "`for ((i, x) in xs.enumerate())`",
        ),
        ("for (i in 5) {\n    print(i)\n}\n", "`for (i in 0..n)`"),
        ("print([1, 2][-1])\n", "`xs.last()`"),
        ("print([1, 2].forEach(x => x))\n", "`for (x in xs)"),
        (
            "let words := [\"a\"]\nprint(\", \".join(words))\n",
            "`words.join(\", \")`",
        ),
        ("print([1, 2].countBy(x => x))\n", "`xs.groupBy(x => x)"),
        (
            "trait P {}\nextend P {\n    function f(p : P) : Int = 1\n}\n",
            "Give the trait a method with a body",
        ),
    ]);
}

#[test]
fn a_misspelled_name_suggests_the_nearest_one() {
    hints(&[
        ("pritn(1)\n", "Did you mean `print`?"),
        ("let count := 1\nprint(conut)\n", "Did you mean `count`?"),
        ("let xs : Lsit[Int] = []\n", "Did you mean `List`?"),
        ("print(completelyDifferent)\n", "Declare or import it"),
        ("total = 3\n", "`let mut total := ...`"),
    ]);
}

#[test]
fn a_library_name_says_which_module_has_it() {
    hints(&[
        ("print(Rng.seeded(1))\n", "`import std.random.{Rng}`"),
        ("print(math.sqrt(2.0))\n", "`import std.math as math`"),
        ("import std.jsn\n", "Did you mean `std.json`?"),
        ("import std.random.{Rgn}\n", "Did you mean `Rng`?"),
        ("import std.json.{decode}\n", "`json.decode(...)`"),
        (
            "import std.math as math\nprint(math.sqroot(2.0))\n",
            "Did you mean `sqrt`?",
        ),
    ]);
}

#[test]
fn a_value_of_another_type_names_the_conversion() {
    let start = "let n := 3\nlet d := 2.5\nlet o := Some(3)\nlet xs := [1, 2]\n";
    for (line, expected) in [
        ("let a : double = n", "`n.toDouble()`"),
        ("let a : double = n + 1", "`n.toDouble()`"),
        ("let a : Int = d", "`d.round().toInt()`"),
        ("let a : String = n", "`n.text()`"),
        ("let a : Int = \"3\"", "Write `3`"),
        ("let a : double = \"2.5\"", "Write `2.5`"),
        ("let t := \"3\"\nlet a : Int = t", "`parseInt(t)?`"),
        ("let a : Option[Int] = n", "`Some(n)`"),
        ("let a : Int = o", "`o ?? fallback`"),
        ("let a : Int = parseInt(\"3\")", "`parseInt(\"3\")?`"),
        ("let a : Bool = n", "`n != 0`"),
        (
            "let a : List[Int] = xs.map(x => x)",
            "`xs.map(x => x).toList()`",
        ),
        ("let a : List[Int] = xs.toSet()", "`xs.toSet().toList()`"),
        ("let a : Set[Int] = xs", "`xs.toSet()`"),
        ("print(n * d)", "`n.toDouble()`"),
        ("print(n == d)", "`n.toDouble()`"),
        ("print(\"a\" + n)", "`f\"{name}: {count}\"`"),
        ("print(o + 1)", "`o ?? fallback`"),
        ("print(xs.map(x => x))", ".toList()"),
        ("print(xs.map(x => x) == [1, 2])", ".toList()"),
        ("print(n ?? 0)", "leave `??` out"),
    ] {
        hints(&[(&format!("{start}{line}\n"), expected)]);
    }
}

#[test]
fn print_says_how_it_differs_from_other_languages() {
    hints(&[
        ("print(1, end = \"\")\n", "`io.write(text)` writes text"),
        ("print(1, 2, separator = \"\")\n", "`sep = \", \"`"),
        ("print(1, sep = 3)\n", "Write `\"3\"`"),
        ("print(\"x\", parseInt(\"3\"))\n", "`parseInt(\"3\")?`"),
        (
            "class Dark { new() {} }\nprint(1, Dark())\n",
            "Declare has Text",
        ),
    ]);
}

/// An error is often the first of several about the same mistake. The others say nothing new.
#[test]
fn one_mistake_gives_one_error() {
    for source in [
        "let xs := unknownList\nprint(xs.sorted())\nprint(xs + [1])\n",
        "print(`a`)\n",
        "let x := unknownValue\nprint(f\"{x}\")\n",
    ] {
        assert_eq!(errors(source).len(), 1, "{source}\n{:#?}", errors(source));
    }
}

#[test]
fn a_loop_over_a_cursor_names_the_collection() {
    hints(&[
        (
            "let m := Map(\"a\" => 1)\nfor ((k, v) in m.items()) { print(k, v) }\n",
            "a loop walks `m` itself",
        ),
        (
            "let xs := [1, 2]\nprint(xs.items().map(x => x + 1).toList())\n",
            "call `map` on the collection itself",
        ),
        ("import std.fs\nprint(fs.readText(\"a\")?)\n", "`readFile`"),
    ]);
}
