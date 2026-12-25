//! `??` with a value or Error on its left side. tests/checker.rs has the cases with an Option.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn run(source: &str, command: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .args([command, "main.kes"])
        .current_dir(directory.path())
        .output()
        .unwrap()
}

#[test]
fn a_fallback_replaces_a_failure() {
    let source = r####"import std.json
import std.io
record Settings(size : Int = 3, name : String = "x")
class Card { public final name : String
 new(name : String) { this.name = name } }
enum Bad extends Error { Empty(String), Odd(Int) }
function card(ok : Bool) : Card or Error = if ok then Card("made") else Error("no card " + "x" * 30)
function small(n : Int) : Int or Bad = if n == 0 then Empty("zero" * 9) else if n.isOdd() then Odd(n) else n
function find(n : Int) : Option[String] or Error = match n { 0 => Error("broken"), 1 => None, _ => Some("found") }
function save(ok : Bool) : void or Error = if ok then {} else Error("full")
function strict(n : Int) : String or Error { return find(n)? ?? "none" }
function named(text : String) : Int or Error { let n := parseInt(text) ?? return Error("not a number: " + text)
 return n + 1 }
print(parseInt("12") ?? 0)
print(parseInt("x") ?? 0)
print((small(0) ?? -1, small(1) ?? -1, small(4) ?? -1))
print((card(true) ?? Card("spare")).name)
print((card(false) ?? Card("spare")).name)
for (n in 0..3) { print((find(n) ?? None) ?? "nothing") }
for (n in 0..3) { match strict(n) { Error(e) => print(f"error {e}"), t => print(t) } }
print(match named("7") { Error(e) => f"{e}", n => f"{n}" })
print(match named("z") { Error(e) => f"{e}", n => f"{n}" })
let settings : Settings := json.decode("{}") ?? Settings(9, "fallback")
print(settings)
print((json.decode("nope") ?? Settings(9, "fallback")).size)
save(true) ?? print("not saved")
save(false) ?? print("not saved")
let held := card(false)
print([parseInt(t) ?? 0 for t in ["1", "b", "3"]])
let mut total := 0
for (t in ["1", "b", "3"]) { let n := parseInt(t) ?? continue
 total += n }
print(total)
print(parseInt("b") ?? parseInt("5") ?? 1)
"####;
    let output = run(source, "run");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{errors}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        r####"12
0
(-1, -1, 4)
made
spare
nothing
nothing
found
error RuntimeError.Message("broken")
none
found
8
RuntimeError.Message("not a number: z")
Settings(size = 3, name = x)
9
not saved
[1, 0, 3]
4
5
"####
    );
}

#[test]
fn a_fallback_hides_no_second_layer() {
    let refused = |source: &str, expected: &str| {
        let output = run(source, "check");
        let text = String::from_utf8_lossy(&output.stdout).to_string()
            + &String::from_utf8_lossy(&output.stderr);
        assert!(
            text.contains(expected),
            "expected {expected}:\n{source}\n{text}"
        );
    };
    let find = "function find(n : Int) : Option[String] or Error = None\n";
    refused(
        &format!("{find}print(find(1) ?? \"x\")\n"),
        "`find(1)? ?? ...`, or replace both with `(find(1) ?? None) ?? ...`",
    );
    refused("print(3 ?? 4)\n", "E_OPTION_FALLBACK");
    refused("print(parseInt(\"3\") ?? \"x\")\n", "E_TYPE");
    refused(
        "function two(n : Int) : Int or String or Error = 1\nprint(two(1) ?? 2)\n",
        "Handle each case in a match",
    );
    // A comparison binds tighter than `??`, so the hint shows where the brackets go.
    refused(
        "let a : Option[String] = Some(\"x\")\nif a ?? \"\" != \"y\" { print(1) }\n",
        "Write `(a ?? \"\") != \"y\"`.",
    );
    refused(
        "print(parseInt(\"3\") ?? 0 > 2)\n",
        "Write `(parseInt(\"3\") ?? 0) > 2`.",
    );
}
