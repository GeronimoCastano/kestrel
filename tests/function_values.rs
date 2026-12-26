//! Functions held in names, and the methods that decide how a value prints.
use std::process::Command;

fn stdout(source: &str) -> String {
    let dir = kestrel::native::TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("main.kes");
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_function_that_can_fail_keeps_its_declared_result() {
    let output = stdout(
        r#"
function outer() : Int or Error with Effects {
    let f : String -> Int or Error := t => parseInt(t)?
    let got := f("nope") ?? 7
    print("still here", got)
    let g : String -> Int or Error := t => t.length()
    let n := match g("abc") { Error(_) => -1, value => value }
    let mut seen : List[String] := []
    let h : mut (String -> Int or Error) := t => {
        seen = seen + [t]
        if t == "" { return Error("empty") }
        t.length()
    }
    print(h("ab") ?? -1, h("") ?? -1, h("abc")?)
    print(seen)
    let parsed := ["1", "x"].map(t => parseInt(t) ?? 0).toList()
    got + n + parsed.length()
}
print(outer() ?? -1)
"#,
    );
    // The failure stays inside `f`, so the function around it goes on.
    assert_eq!(output, "still here 7\n2 -1 3\n[ab, , abc]\n12\n");
}

#[test]
fn a_record_goes_through_a_function_that_can_fail() {
    let output = stdout(
        r#"
record Point(x : Int)
let plain : Int -> Point or Error := x => Point(x)
let parsed : String -> Point or Error := t => Point(parseInt(t)?)
print(plain(1)?.x, parsed("3")?.x, (parsed("x") ?? Point(9)).x)
"#,
    );
    assert_eq!(output, "1 3 9\n");
}

#[test]
fn an_own_text_method_with_another_shape_leaves_printing_alone() {
    let output = stdout(
        r#"
import std.http.{Request}
import std.test.{assertEq}
record Fails(a : Int) { public function text() : String or Error = Error("no") }
record Number(a : Int) { public function text() : Int = 5 }
record Takes(a : Int) { public function text(b : Int) : String = "x" }
record Prints(a : Int) { public function text() : String = "mine" }
print(Fails(1), [Number(2)], Takes(3), Prints(4), [Prints(5)])
print(Number(2).text(), Takes(3).text(1), Fails(1).text() ?? "failed")
let sent : List[Request] := []
assertEq(sent, [])
"#,
    );
    assert_eq!(
        output,
        "Fails(a = 1) [Number(a = 2)] Takes(a = 3) mine [mine]\n5 x failed\n"
    );
}
