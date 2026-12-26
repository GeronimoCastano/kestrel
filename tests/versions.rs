//! Functions with several versions: as a value, before a lambda, and beside an argument with an error.
use kestrel::{modules::check_source, native::TemporaryDirectory};
use std::process::Command;

fn run(source: &str) -> String {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args(["run", "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The codes of the errors, in order.
fn codes(source: &str) -> Vec<&'static str> {
    let checked = check_source("main.kes", source);
    checked.checked.diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn a_name_with_several_versions_is_a_value() {
    let program = r#"
function show(t : Int) : String = f"i{t}"
function show(t : Int, p : String) : String = f"{p}{t}"
function kind(t : Int) : String = "int"
function kind(t : String) : String = "text"
function apply(f : (Int, String) -> String) : String = f(3, "x")
class Maker {
    new() {}
    public function make(n : Int) : String = f"m{n}"
    public function make(n : String) : String = f"s{n}"
}
print([1, 2].map(show).toList(), [1].map((show)).toList())
print(["a"].map(kind).toList(), [1].map(kind).toList())
print(apply(show))
let f : Int -> String := show
let g : List[Int -> String] := [show, kind]
print(f(4), g.map(h => h(5)).toList())
let maker := Maker()
print([1].map(maker.make).toList(), [1, 2].groupBy(kind))
"#;
    assert_eq!(
        run(program),
        "[i1, i2] [i1]\n[text] [int]\nx3\ni4 [i5, int]\n[m1] Map(int => [1, 2])\n"
    );
}

#[test]
fn flat_map_takes_a_list_or_an_option() {
    let program = r#"
record P(name : String, xs : List[Int])
function half(n : Int) : Option[Int] = if n % 2 == 0 then Some(n / 2) else None
function twice(n : Int) : List[Int] = [n, n]
print([1, 2, 3, 4].flatMap(half), [1, 2].flatMap(twice))
print([1, 2].flatMap(n => [n, n * 10]), [1, 2, 3].flatMap(n => if n > 1 then Some(f"v{n}") else None))
print(["a b", "c"].flatMap(line => line.split(" ")), [Some(1), None, Some(3)].flatMap(x => x))
print(["1", "x", "3"].flatMap(t => match parseInt(t) { Error(_) => None, n => Some(n) }))
print(["a", "bb"].flatMap(t => if t.length() > 1 then Some(P(t, [1])) else None))
let ys : List[double] := [1, 2].flatMap(n => [1, 2.5])
let zs : List[double] := [1, 2].flatMap(n => {
    let k := n
    [1]
})
print(ys, zs)
"#;
    assert_eq!(
        run(program),
        "[1, 2] [1, 1, 2, 2]\n[1, 10, 2, 20] [v2, v3]\n[a, b, c] [1, 3]\n[1, 3]\n\
         [P(name = bb, xs = [1])]\n[1.0, 2.5, 1.0, 2.5] [1.0, 1.0]\n"
    );
}

#[test]
fn a_lambda_knows_what_every_version_gives_it() {
    let program = r#"
extend Int {
    public function pick(n : Int, f : Int -> String) : String = f(n)
    public function pick(n : Int, f : Int -> Int) : Int = f(n)
}
print(3.pick(k => k.toDouble().text()), 3.pick(k => k + 1))
"#;
    assert_eq!(run(program), "3.0 4\n");
}

#[test]
fn one_mistake_is_one_error() {
    for (source, code) in [
        ("print([1].flatMap(n => wrong(n)))\n", "E_UNKNOWN_NAME"),
        ("print([1].flatMap(n => n.upper()))\n", "E_UNKNOWN_MEMBER"),
        ("print([1].flatMap(n => n + 1))\n", "E_CALL_ARGUMENTS"),
        (
            "let xs := [Some(1)].map(o => o.unwrap()).toList()\nlet m := xs.groupBy(x => x.size)\nfor ((k, v) in m) {\n    print(k, v.length(), v.map(x => x.size).toList())\n}\n",
            "E_UNKNOWN_MEMBER",
        ),
        (
            "let a := \"x\" + f(r\"\\\"(\\S+) \\\"x\\\"\")\n",
            "E_STRING_ESCAPE",
        ),
    ] {
        assert_eq!(codes(source), [code], "{source}");
    }
    // A raw string that ends in a backslash is one, and other errors of its line stay.
    assert_eq!(codes("print(r\"C:\\temp\\\")\n"), Vec::<&str>::new());
    assert_eq!(codes("print(r\"C:\\temp\\\", wrong)\n"), ["E_UNKNOWN_NAME"]);
}
