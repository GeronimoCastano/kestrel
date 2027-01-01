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
        (
            "print(match 3 { n : Int if n > 2 => 1, _ => 2 })\n",
            "`t => ...`",
        ),
        (
            "function label(height : Int = 1, hoverFontWeight : Int = 2, fontWeight : Int = 3) : Int = height + hoverFontWeight + fontWeight\nprint(label(weight = 700))\n",
            "`fontWeight`",
        ),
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
        ("print(math.sqrt(2.0))\n", "`import std.math`"),
        ("import std.jsn\n", "Did you mean `std.json`?"),
        ("import std.random.{Rgn}\n", "Did you mean `Rng`?"),
        ("import std.json.{decode}\n", "`json.decode(...)`"),
        (
            "import std.math\nprint(math.sqroot(2.0))\n",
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
        (
            "let a : List[double] = [2.5, ..xs]",
            "`..xs.map(x => x.toDouble())`",
        ),
        ("let ds := [2.5]\nprint(ds + [n])", "`n.toDouble()`"),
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
        "let m := Map(\"a\" => 1)\nlet xs := m.items().map(((k, v)) => (k.length(),\n    v.foo, v + 1)).toList()\nfor (x in xs.sorted(key = p => -p[0])) { print(x[1], f\"{x[0] * 2:>4}\") }\n",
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
        (
            "import std.fs\nfor (line in fs.lines(\"a\")?) { print(line) }\n",
            "`fs.readFile(path)?.lines()`",
        ),
        (
            "using f := open(\"a\")? { for (line in f) { print(line) } }?\n",
            "`while let Some(line) := f.nextLine()? { ... }`",
        ),
    ]);
}

#[test]
fn a_body_that_gives_no_value_says_how_to_drop_the_last_one() {
    let start = "function g(n : Int) : Int with Effects { print(n)\n n }\nfunction h(n : Int) : Int or Error with Effects { print(n)\n n }\nfunction run(f : () -> void or Error with Effects) : void or Error with Effects = f()\n";
    for (line, expected) in [
        (
            "function f() : void with Effects { g(1) }",
            "`let _ := g(1)`",
        ),
        (
            "function f() : void or Error with Effects { h(1)? }",
            "`let _ := h(1)?`",
        ),
        (
            "function f() : void or Error with Effects { h(1) }",
            "`let _ := h(1)?`",
        ),
        (
            "function f() : void or Error with Effects = h(1)",
            "`{ let _ := h(1)? }`",
        ),
        ("run(() => h(1)?)?", "`{ let _ := h(1)? }`"),
        ("run(() => { h(1)? })?", "`let _ := h(1)?`"),
    ] {
        hints(&[(&format!("{start}{line}\n"), expected)]);
    }
}

#[test]
fn a_constructor_that_can_fail_and_a_map_of_many_have_their_form() {
    hints(&[
        (
            "class Store { public final n : Int\npublic new(n : Int) or Error { this.n = n } }\n",
            "`static function open(path : String) : Store or Error`",
        ),
        (
            "let m := Map(n => n * n for n in [1, 2])\n",
            "`[(u.id, u.name) for u in users].toMap()`",
        ),
        ("print(n for n in [1, 2])\n", "`[x * 2 for x in xs]`"),
        ("let x := Some(1)\nprint(x is None)\n", "`x == None`"),
        (
            "print(!(parseInt(\"a\") is Error))\n",
            "`match x { Error(_) => true, _ => false }`",
        ),
    ]);
}

#[test]
fn a_method_that_waits_with_its_function_offers_a_list() {
    let start = "function seen(n : Int) : Bool with Effects { print(n)\n n > 1 }\n";
    for (line, expected) in [
        (
            "print([1, 2].filter(n => seen(n)).toList())",
            "`[x for x in xs if test(x)]`",
        ),
        (
            "print([1, 2].map(n => seen(n)).toList())",
            "`[load(x) for x in xs]`",
        ),
    ] {
        hints(&[(&format!("{start}{line}\n"), expected)]);
    }
}

#[test]
fn a_module_with_a_capital_letter_is_imported_and_renamed() {
    hints(&[
        (
            "print(math.sqrt(2.0))\n",
            "Import the module: `import std.math`.",
        ),
        ("print(Math.sqrt(2.0))\n", "`math` with small letters"),
        ("print(JSON.encode(1))\n", "`json` with small letters"),
        (
            "let s : Set[Int] := Set([1, 2])\n",
            "`[1, 2].toSet()`, or the items alone",
        ),
    ]);
}

#[test]
fn a_guessed_member_names_the_ones_that_are_there() {
    hints(&[
        (
            "record Point(x : double, y : double)\nprint(Point(1.0, 2.0).kind)\n",
            "`Point` has `x` and `y`.",
        ),
        (
            "import std.http.{Response}\nprint(Response.redirect(\"/\"))\n",
            "`Response` has `json`.",
        ),
        (
            "import std.datetime\nprint(datetime.DateTime.now())\n",
            "`datetime.now(...)`",
        ),
        (
            "enum Size {\n    Small\n    Large\n}\nlet size := Size.Medium\nprint(size == Size.Small)\n",
            "`Size` has `Small` and `Large`.",
        ),
        (
            "enum Size {\n    Small\n    Large\n}\nlet size := Size.Lagre\nprint(size == Size.Small)\n",
            "Did you mean `Large`?",
        ),
        (
            "record Point(x : double, y : double)\nprint(Point.origin())\n",
            "`static function` in `Point`",
        ),
        (
            "class Door { public final wide : Int = 1\n    final hidden : Int = 2\n    public function open() : Int = this.hidden }\nprint(Door().kind)\n",
            "`Door` has `open` and `wide`.",
        ),
    ]);
}

#[test]
fn a_function_called_as_a_method_and_a_reversed_sort_show_their_form() {
    hints(&[
        (
            "import std.datetime\nprint(datetime.now().format(\"%Y\"))\n",
            "`datetime.format(datetime.now(), ...)`",
        ),
        (
            "record Crate(w : Int)\nfunction area(b : Crate) : Int = b.w\nprint(Crate(3).area())\n",
            "`area(Crate(3))`",
        ),
        (
            "print([2, 1].sorted(reverse = true))\n",
            "`.sorted().reversed()`",
        ),
        (
            "import std.json\nrecord Size(w : Int)\nlet size := json.decode[Size](\"{}\")?\nprint(size.w)\n",
            "`let value : Size := json.decode(...)`",
        ),
        ("print(\"abc\".slice(1))\n", "`\"abc\"[1:]`"),
        (
            "let name := \"Ada\"\nprint(name?.toUpper())\n",
            "`name.toUpper`",
        ),
        (
            "function size(b : Bytes) : Int = b.length()\nlet word := \"abc\"\nprint(size(word))\n",
            "`word.bytes()`",
        ),
        (
            "function f(x : String) : Int { let y := match parseInt(x) { Error(_) => 0, x => x + 1 }\ny }\nprint(f(\"1\"))\n",
            "Choose a new name.",
        ),
        (
            "import std.random\nprint(random.secureToken(4))\n",
            "`secureBytes`",
        ),
        (
            "record Crate(w : Int)\nprint([Crate(1)].sorted(key = b => b.w, reverse = true).length())\n",
            "`.sorted(key = f).reversed()`",
        ),
    ]);
}

#[test]
fn a_change_after_an_arrow_stands_in_braces() {
    hints(&[
        (
            "let mut n := 0\nmatch parseInt(\"a\") {\n    Error(_) => n += 1,\n    v => { n = v },\n}\nprint(n)\n",
            "`=> { n += 1 }`",
        ),
        (
            "let mut n := 0\nfor (x in [1]) {\n    match x {\n        1 => n = 2,\n        _ => {},\n    }\n}\nprint(n)\n",
            "`=> { n = 2 }`",
        ),
        (
            "let mut n := 0\n[1, 2].forEach(x => n += x)\nprint(n)\n",
            "`=> { n += x }`",
        ),
        (
            "match 1 {\n    1 => for (i in 0..2) { print(i) },\n    _ => {},\n}\n",
            "`=> { for ... }`",
        ),
        ("let f := x => let y := x\n", "`=> { let ... }`"),
        (
            "let Some(m) := Some(1) else { print(0) }\n",
            "`let Some(x) := xs.first() otherwise { return 0 }`",
        ),
        (
            "import std.regex\nlet line := regex.compile(\"a\")?\nprint(line.match(\"a\"))\n",
            "`match` is a word of the language",
        ),
    ]);
}

#[test]
fn a_body_with_statements_after_an_equals_sign_stands_in_braces() {
    let class = "class A {\n    public var n : Int = 0\n";
    for source in [
        format!("{class}}}\nfunction f(mut a : A) : Int =\n    a.n = 3\n    a.n + 1\n"),
        format!("{class}}}\nfunction f(mut a : A) : void = a.n = 3\nprint(1)\n"),
        format!(
            "{class}    public mut function add() : void =\n        this.n += 1\n}}\nprint(1)\n"
        ),
        "function f(x : Int) : Int =\n    let y := x + 1\n    y * 2\nprint(f(1))\n".into(),
        "function f(x : Int) : Int =\n    if x > 2 { return 3 }\n    x + 1\nprint(f(1))\n".into(),
        "function f(x : Int) : void with Effects =\n    print(x)\n\n    print(x + 1)\nf(1)\n"
            .into(),
    ] {
        let found = errors(&source);
        assert_eq!(found.len(), 1, "{source}{found:?}");
        assert_eq!(found[0].0, "E_BODY", "{source}{found:?}");
    }
    // One expression may take several lines, and the next declaration may have any indent.
    for source in [
        "function f(x : Int) : List[Int] =\n    [1, 2]\n        .map(y => y + x)\n        .toList()\nprint(f(1))\n",
        "function f(x : Int) : Int =\n    x + 1\nlet x2 := 3\nprint(f(x2))\n",
        "class A {\n    final n : Int = 1\n    public function f(x : Int) : Int =\n        this.n + x\n    public function g() : Int = this.n\n}\nprint(A().f(2), A().g())\n",
    ] {
        let found = errors(source);
        assert!(found.is_empty(), "{source}{found:?}");
    }
}

#[test]
fn a_type_with_a_name_that_is_taken_gives_one_error() {
    let uses =
        "function page(r : Reader) : String = r.page\nprint(page(Reader()), Reader().page)\n";
    let mine = format!("class Reader {{ public var page : String = \"\" }}\n{uses}");
    assert_eq!(
        errors(&mine),
        [(
            "E_DUPLICATE_NAME".into(),
            "Give your type another name.".into()
        )]
    );
    assert_eq!(
        errors(
            "import std.http.{Response}\nrecord Response(a : Int)\nprint(Response(1).a, Response(a = 2).a)\n"
        ),
        [(
            "E_DUPLICATE_NAME".into(),
            "Give your type another name, or leave the import out.".into()
        )]
    );
}
