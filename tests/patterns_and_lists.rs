//! Constants in patterns, Lists built from other sequences, values given to union parameters, and
//! what a program reports when C code crashes. `check` and `build` must agree on each form.
use kestrel::{
    core,
    modules::{ProjectCheck, check_path, check_source},
    native::{self, TemporaryDirectory},
};
use std::{
    fs,
    process::{Command, Output},
};

const CLASS: &str = "class C {\n    public var n : Int\n    new(n : Int) { this.n = n }\n}\n";

fn checked(source: &str) -> ProjectCheck {
    ProjectCheck {
        modules: vec![check_source("test.kes", source)],
    }
}
fn execute(project: &ProjectCheck) -> Output {
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    let program = core::lower(project).unwrap_or_else(|errors| panic!("{errors:#?}"));
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    Command::new(&binary).output().unwrap()
}
fn text(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
fn stdout(source: &str) -> String {
    text(execute(&checked(source)))
}
/// What a program prints that uses methods written in the library.
fn printed_by_file(source: &str) -> String {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("app.kes");
    fs::write(&file, source).unwrap();
    text(execute(&check_path(&file, dir.path()).unwrap()))
}
fn refuses(source: &str, code: &str) {
    let found = checked(source).render_diagnostics();
    assert!(found.contains(code), "{code} expected:\n{found}\n{source}");
}

#[test]
fn a_constant_matches_the_values_equal_to_it() {
    let output = stdout(
        r#"const RED : Int = 1
const BLUE : Int = -2
const SUM := RED + 4
const NAME := "ann"
const HALF := 0.5
const THREE : Nat = 3
function f(n : Int) : String = match n { RED => "red", BLUE | SUM => "blue or sum", 7 => "seven", _ => "other" }
function g(s : String) : Bool = match s { NAME => true, _ => false }
function h(x : double) : Bool = match x { HALF => true, _ => false }
function k(n : Nat) : Int = match n { THREE => 3, _ => 0 }
print([f(1), f(-2), f(5), f(7), f(9)])
print((g("ann"), g("bob"), h(0.5), h(0.6), k(3), k(4)))
"#,
    );
    assert_eq!(
        output,
        "[red, blue or sum, blue or sum, seven, other]\n(true, false, true, false, 3, 0)\n"
    );
}

#[test]
fn a_constant_matches_inside_another_pattern() {
    let output = stdout(
        r#"const RED : Int = 1
const NAME := "ann"
function o(v : Option[Int]) : String = match v { Some(RED) => "red", Some(_) => "some", None => "none" }
function t(p : (Int, String)) : String = match p { (RED, NAME) => "both", (RED, _) => "red", _ => "no" }
function l(xs : List[Int]) : String = match xs { [RED, ..rest] => f"{rest.length()}", _ => "no" }
print([o(Some(1)), o(Some(2)), o(None)])
print([t((1, "ann")), t((1, "x")), t((2, "ann"))])
print([l([1, 2, 3]), l([2, 2])])
if let Some(RED) := Some(3) { print("wrong") } else { print("other") }
"#,
    );
    assert_eq!(
        output,
        "[red, some, none]\n[both, red, no]\n[2, no]\nother\n"
    );
}

#[test]
fn a_let_may_still_use_the_name_of_a_constant() {
    let output = stdout(
        "const X : Int = 2\nfunction f(p : (Int, Int)) : Int {\n    let (X, y) := p\n    X + y\n}\nprint(f((5, 6)))\n",
    );
    assert_eq!(output, "11\n");
}

#[test]
fn an_imported_constant_matches_by_its_name_and_through_its_module() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("palette.kes"),
        "public const RED : Int = 1\npublic const BLUE : Int = 2\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("app.kes"),
        "import palette\nimport palette.{BLUE}\nfunction f(n : Option[Int]) : String = match n { Some(palette.RED) => \"red\", Some(BLUE) => \"blue\", _ => \"other\" }\nprint([f(Some(1)), f(Some(2)), f(Some(3))])\n",
    )
    .unwrap();
    let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
    assert_eq!(text(execute(&project)), "[red, blue, other]\n");
}

#[test]
fn a_constant_pattern_does_not_complete_a_match_and_keeps_its_type() {
    let red = "const RED : Int = 1\n";
    refuses(
        &format!("{red}function f(n : Int) : String = match n {{ RED => \"red\" }}\n"),
        "E_MATCH_EXHAUSTIVE",
    );
    refuses(
        &format!("{red}function f(s : String) : Int = match s {{ RED => 1, _ => 0 }}\n"),
        "E_TYPE",
    );
    refuses(
        "const YES : Bool = true\nfunction f(b : Bool) : Int = match b { YES => 1, _ => 0 }\n",
        "E_PATTERN_CONSTANT",
    );
    refuses(
        "function f(n : Int) : Int = match n { GREEN => 1, _ => 0 }\n",
        "E_PATTERN_CASE",
    );
}

#[test]
fn a_value_given_to_a_union_parameter_matches_every_part() {
    let output = stdout(
        r#"const RED : Int = 1
function u(v : Int or String) : String = match v { RED => "red", "a" => "letter", _ => "other" }
function e(v : Int or Error) : String = match v { Error(_) => "error", 2 => "two", _ => "other" }
let named : Int or String = "a"
print([u(1), u("a"), u(3), u("b"), u(named), u(v = 1)])
print([e(1), e(2)])
"#,
    );
    assert_eq!(
        output,
        "[red, letter, other, other, letter, red]\n[other, two]\n"
    );
}

/// An Array keeps a class instance in its slot, so a List cannot share it.
#[test]
fn a_list_of_items_that_an_array_or_map_keeps_is_refused_by_check() {
    let rows = format!("{CLASS}let rows : Array[C] = Array.empty()\nrows.append(C(1))\n");
    for expression in [
        "rows.toList()",
        "[..rows]",
        "[C(2), ..rows.toList()]",
        "[C(2)] + rows.filter(c => c.n > 0)",
        "rows.sorted(key = c => c.n)",
        "rows.filter(c => c.n > 0).toList()",
        "[C(2)].map(c => c).toList()",
        "[..[C(2)].map(c => if c.n > 0 then c else c)]",
        "Map(1 => C(1)).toList()",
    ] {
        refuses(
            &format!("{rows}print(({expression}).length())\n"),
            "E_MOVE_BORROWED",
        );
    }
    refuses(
        &format!("{rows}let kept := rows.filter(c => c.n > 0)\nprint(kept.toList().length())\n"),
        "E_MOVE_BORROWED",
    );
    refuses(
        &format!("{rows}function same(c : C) : C = c\nprint([C(1)].map(same).toList().length())\n"),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn a_list_still_takes_items_it_can_copy_share_or_own() {
    let output = stdout(&format!(
        "{CLASS}record P(name : String)\nlet ps : Array[P] = Array.empty()\nps.append(P(\"a\"))\nlet cs : List[C] = [C(1), C(2)]\nprint([P(\"b\"), ..ps.toList()].length())\nprint([..cs, C(3)].length())\nprint(cs.filter(c => c.n > 1).toList().length())\nprint([..cs.map(c => C(c.n + 1))].map(c => c.n).toList())\n"
    ));
    assert_eq!(output, "2\n3\n1\n[2, 3]\n");
}

#[test]
fn plus_joins_a_list_and_a_lazy_sequence() {
    let output = stdout(&format!(
        "{CLASS}let xs := [3, 1, 2]\nprint(xs.filter(x => x > 1) + [9])\nprint([9] + xs.map(x => x * 2))\nprint(xs.filter(x => x > 1) + xs.filter(x => x < 3))\nprint([7] + (0..3) + [8])\nlet cs : List[C] = [C(1), C(2)]\nlet more := cs.filter(c => c.n > 1) + [C(5)]\nprint(more.map(c => c.n).toList())\n"
    ));
    assert_eq!(
        output,
        "[3, 2, 9]\n[9, 6, 2, 4]\n[3, 2, 1, 2]\n[7, 0, 1, 2, 8]\n[2, 5]\n"
    );
    for source in [
        "print([1].map(x => x) + [\"a\"])\n",
        "print([1].map(x => x) + 1)\n",
        "print([1].map(x => x) - [1])\n",
    ] {
        refuses(source, "E_OPERATOR_TRAIT");
    }
}

#[test]
fn atan2_reads_the_quadrant_from_both_signs() {
    let output = stdout(
        "import std.math.{atan2}\nlet f := atan2\nprint(atan2(1.0, -1.0))\nprint(f(-1.0, 0.0))\nprint(atan2(0.0, 1.0))\n",
    );
    assert_eq!(output, "2.356194490192345\n-1.5707963267948966\n0.0\n");
}

#[cfg(unix)]
#[test]
fn a_crash_in_c_code_is_not_reported_as_a_stack_overflow() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    fs::write(
        dir.path().join("poke.h"),
        "#include <pthread.h>\nstatic inline void poke(void) { *(volatile int *)8 = 1; }\n\
         static void *other(void *unused) { (void)unused; poke(); return NULL; }\n\
         static inline void poke_beside(void) { pthread_t made; pthread_create(&made, NULL, other, NULL); \
         pthread_join(made, NULL); }\n",
    )
    .unwrap();
    for (call, run, place) in [
        ("poke()", "work()\n", "the main thread"),
        ("poke()", "scope { spawn work() }\n", "a task"),
        ("poke_beside()", "work()\n", "a thread of the C library"),
    ] {
        fs::write(
            dir.path().join("app.kes"),
            format!("boundary\nimport c \"poke.h\"\nfunction work() : void with Effects {{ unsafe {{ {call} }} }}\n{run}"),
        )
        .unwrap();
        let project = check_path(dir.path().join("app.kes"), dir.path()).unwrap();
        let output = execute(&project);
        let message = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(
            message.contains("native code crashed"),
            "{place}: {message}"
        );
        assert!(!message.contains("stack overflow"), "{place}: {message}");
        // The signal reaches the system, which writes its own crash report.
        assert_eq!(output.status.code(), None, "{place}");
    }
}

#[test]
fn a_question_mark_passes_its_option_to_a_method_that_takes_a_function() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = dir.path().join("test.kes");
    fs::write(
        &file,
        r#"
class Shelf {
    public var size : Int = 1
    public function find(name : String, extra : Int = 0) : Option[Int] or Error =
        if name == "a" then Some(this.size + extra) else if name == "b" then None else Error("no shelf")
}
function look(s : Shelf, name : String) : Option[Int] or Error with Effects {
    print((s.size, s.find(name)?.map(x => x + 1)))
    s.find(name, 5)?.map(x => x * 10).filter(x => x > 0)
}
function main() : void with Effects {
    for (name in ["a", "b", "c"]) {
        match look(Shelf(), name) { Error(_) => print("stopped"), found => print(found) }
    }
}
main()
"#,
    )
    .unwrap();
    assert_eq!(
        text(execute(&check_path(&file, dir.path()).unwrap())),
        "(1, Some(2))\nSome(60)\n(1, None)\nNone\nstopped\n"
    );
}

#[test]
fn a_value_may_leave_the_loop_that_computes_it() {
    assert_eq!(
        stdout(
            r#"
class Crate { public var n : Int; new(n : Int) { this.n = n } }
function step(n : Int) : String or Error = if n == 1 then Error("no") else f"n{n}"
function go() : void with Effects {
    for (i in 0..6) {
        let first := if i == 2 { continue } else { f"v{i}" }
        let second := match step(i) {
            Error(_) => { let words := f"skip {i}"
                print(words)
                continue },
            text => text,
        }
        let held := match i { 4 => break, n => Crate(n) }
        let tried := try { step(i)? } catch _e { break }
        let found := if i == 0 then Some("some") else None
        let third := match found { Some(x) => x, None => { if i == 5 { break } else { continue } } }
        print(f"{first} {second} {held.n} {tried} {third}")
    }
    let mut left := ["a", "b", "stop", "c"]
    while true {
        let next := if let Some(x) := left.get(0) { if x == "stop" { break } else { x } } else { break }
        left = left[1:]
        print(next)
    }
}
go()
"#
        ),
        "v0 n0 0 n0 some\nskip 1\na\nb\n"
    );
}

#[test]
fn if_let_without_else_does_nothing_when_the_pattern_does_not_match() {
    let output = stdout(
        r#"class Counter { public var n : Int = 0 }
function first(m : Option[Int]) : Int {
    if let Some(n) := m { return n }
    return -1
}
function count(m : Option[String], mut c : Counter) {
    if let Some(text) := m {
        c.n += text.length()
    }
}
print((first(Some(4)), first(None)))
let c := Counter()
for (m in [Some("ab"), None, Some("cde")]) { count(m, c) }
print(c.n)
for (m in [Some(1), None, Some(2), Some(3)]) {
    if let Some(n) := m {
        if n == 1 { continue }
        if n == 3 { break }
        print(n)
    }
}
let nested : Option[Option[Int]] = Some(Some(3))
if let Some(inner) := nested { if let Some(n) := inner { print(n) } }
if let Some(n) := Some(3) { print(n + 1) }
if let (1, s) := (1, "one") { print(s) }
if let Some(b) := Some("a".bytes()) { let _ := b.concat(b) }
"#,
    );
    assert_eq!(output, "(4, -1)\n5\n2\n3\n4\none\n");
    refuses(
        "let m := Some(1)\nlet v : Int = if let Some(n) := m { n }\n",
        "E_TYPE",
    );
    refuses(
        "function f(m : Option[Int]) : Int { if let Some(n) := m { return n } }\n",
        "E_TYPE",
    );
    refuses(
        "function g() : Int or Error = 3\nif let Some(n) := Some(1) { g() }\n",
        "E_UNUSED_ERROR",
    );
}

#[test]
fn bytes_from_a_tuple_or_a_method_go_into_a_union() {
    let output = stdout(
        r#"function two(b : Bytes) : (Bool, Bytes) = (true, b.concat(b))
function named(b : Bytes) : Bytes or Error {
    let (_, twice) := two(b)
    return twice
}
function called(b : Bytes) : Bytes or Error = b.concat(b)
function either(p : (String, Bytes), first : Bool) : String or Bytes {
    let (a, b) := p
    if first { return a }
    return b
}
function kind(v : String or Bytes) : String = match v { "x" => "text", _ => "bytes" }
print((named("ab".bytes())?.length(), called("ab".bytes())?.length()))
print(kind(either(("x", "x".bytes()), true)) + " " + kind(either(("x", "x".bytes()), false)))
"#,
    );
    assert_eq!(output, "(4, 4)\ntext bytes\n");
}

#[test]
fn a_lambda_takes_its_argument_apart() {
    let output = stdout(
        r#"record P(x : Int, y : Int)
print([(1, (2, "a"))].map(((a, (b, c))) => f"{a}{b}{c}").toList())
print(["a", "b"].enumerate().map(((i, s)) => f"{i}{s}").toList())
print([(1, 2), (3, 4)].filter(((_, b)) => b > 2).toList())
print([3, 4].zip([5, 6]).fold(0, (sum, (a, b)) => sum + a * b))
print([P(1, 2)].map((P(x, y)) => x * 10 + y).toList())
let f := ((a, b) : (Int, Int), c : Int) => a + b + c
let k := 5
let kept := [move ((a, b) : (Int, Int)) => a + b + k]
print((f((1, 2), 3), kept[0]((1, 1))))
let ignore : (Int, Int) -> Int = (_, _) => 1
print((ignore(1, 2), [1, 2].map(_ => 3).toList()))
"#,
    );
    assert_eq!(
        output,
        "[12a]\n[0a, 1b]\n[(3, 4)]\n39\n[12]\n(6, 7)\n(1, [3, 3])\n"
    );
    let output = stdout(&format!(
        "{CLASS}let xs := [(C(4), 1)]\nprint(xs.map(((c, k)) => c.n + k).toList())\nprint(xs.length())\n"
    ));
    assert_eq!(output, "[5]\n1\n");
}

#[test]
fn a_pattern_in_a_lambda_covers_every_value() {
    refuses(
        "print([Some(1)].map((Some(a)) => a).toList())\n",
        "E_REFUTABLE_LAMBDA",
    );
    refuses(
        "print([(1, 2)].map(((1, b)) => b).toList())\n",
        "E_REFUTABLE_LAMBDA",
    );
    refuses(
        "print([Some(1)].map((Some(a)) => { a + 1 }).toList())\n",
        "E_REFUTABLE_LAMBDA",
    );
    let found = checked("print([1].map(((a, b)) => { a }).toList())\n").render_diagnostics();
    assert!(found.contains("this lambda gets a `Int`"), "{found}");
    refuses("print([(1, 2)].map(((a, a)) => a).toList())\n", "E_");
    refuses("let f := (_ : Int) => _\n", "E_");
    let found = checked("print([(1, 2)].map((a, b) => a + b).toList())\n").render_diagnostics();
    assert!(
        found.contains("E_LAMBDA_TUPLE") && found.contains("Write `((a, b)) => ...`"),
        "{found}"
    );
    assert_eq!(found.matches("error[").count(), 1, "{found}");
}

#[test]
fn while_let_goes_on_for_as_long_as_the_pattern_matches() {
    let output = printed_by_file(
        r#"function f(xs : List[Option[Int]]) : Int with Effects {
    let mut i := 0
    while let Some(n) := xs[i] {
        invariant i < 4
        i += 1
        if n == 2 { continue }
        if n == 9 { return 99 }
        if n == 5 { break }
        print(n)
    }
    return i
}
print((f([Some(1), Some(2), Some(3), None]), f([Some(5)]), f([Some(9)])))
let waiting := Stack[String]()
waiting.push("b")
waiting.push("a")
while let Some(name) := waiting.pop() {
    while let Some(y) := Some(1) { if y == 1 { break } }
    print(name)
}
"#,
    );
    assert_eq!(output, "1\n3\n(3, 1, 99)\na\nb\n");
    let output = printed_by_file(&format!(
        "{CLASS}let mut s := Stack[C]()\ns.push(C(1))\ns.push(C(2))\nwhile let Some(c) := s.pop() {{ print(c.n) }}\n"
    ));
    assert_eq!(output, "2\n1\n");
    refuses(
        "while let Some(x) := Some(1) { break }\nprint(x)\n",
        "E_UNKNOWN_NAME",
    );
    refuses(
        "while let Some(x) := Some(1) {\n    print(x)\n    invariant 1 < 2\n}\n",
        "E_INVARIANT_CONTEXT",
    );
}

#[test]
fn a_chain_goes_on_in_a_line_that_starts_with_a_dot() {
    let output = stdout(
        r#"let xs := ["a", "b"] // letters
    // in capitals
    .map(s => s.upper())

    .toList()
print(xs)
let o : Option[String] = Some("abc")
print((o
    ?.length()) ?? 0)
let n := 3 +
    [1, 2]
        .length()
if xs
    .contains("A") { print(n) }
"#,
    );
    assert_eq!(output, "[A, B]\n3\n5\n");
    refuses("let a := 1\n..5\n", "E_RANGE_OPEN");
}

#[test]
fn a_fallback_can_leave_and_can_hand_over_an_object() {
    let source = format!(
        "{CLASS}{}",
        r#"function find(n : Int) : Option[C] = if n > 0 then Some(C(n)) else None
function f(n : Int) : Int {
    let c := find(n) ?? return -1
    c.n + 1
}
function g(xs : List[Option[Int]]) : Int {
    let mut s := 0
    for (x in xs) {
        let n := x ?? continue
        if n > 9 { break }
        s += n
    }
    s
}
function h(n : Int) : C {
    let kept := C(100)
    let found := find(n)
    found ?? kept
}
function w(n : Int) : String or Error {
    let name : Option[String] = if n > 0 then Some("a" + f"{n}") else None
    let s := name ?? return Error("nobody")
    s + "!"
}
print((f(3), f(0), g([None, Some(2), Some(3), Some(10), Some(4)])))
print((h(1).n, h(0).n))
print(match w(1) { Error(_) => "none", s => s })
print(match w(0) { Error(e) => e.message(), s => s })
let made := find(0) ?? C(7)
print(made.n)
"#
    );
    assert_eq!(stdout(&source), "(4, -1, 5)\n(1, 100)\na1!\nnobody\n7\n");
    let given = |body: &str| {
        format!(
            "{CLASS}function f(o : Option[C]) : Int {{\n{body}\n}}\nfunction g() : Int {{\n    let a := C(1)\n    let o := Some(C(2))\n    let c := o ?? a\n    a.n\n}}\n"
        )
    };
    refuses(&given("    let c := o ?? C(1)\n    c.n"), "E_MOVE_BORROWED");
    refuses(&given("    0"), "E_USE_AFTER_MOVE");
}

#[test]
fn a_whole_double_becomes_an_int_and_a_fraction_stops() {
    let output = stdout(
        "print((2.7.round().toInt(), (-3.0).toInt(), 1e15.toInt(), (-9223372036854775808.0).toInt()))\n",
    );
    assert_eq!(output, "(3, -3, 1000000000000000, -9223372036854775808)\n");
    for (value, reason) in [
        ("2.7", "has a fraction"),
        ("(0.0 / 0.0)", "does not fit"),
        ("9.3e18", "does not fit"),
        ("9223372036854775808.0", "does not fit"),
    ] {
        let stopped = execute(&checked(&format!("let x := {value}\nprint(x.toInt())\n")));
        let said = String::from_utf8_lossy(&stopped.stderr).into_owned();
        assert!(
            !stopped.status.success() && said.contains(reason),
            "{value}: {said}"
        );
    }
    let found = checked("print(Int(2.7))\n").render_diagnostics();
    assert!(found.contains("x.round().toInt()"), "{found}");
    let found = checked("let p := (1, 2)\nprint(p.0)\n").render_diagnostics();
    assert!(found.contains("`[0]`"), "{found}");
}

#[test]
fn the_names_of_a_mutable_pattern_can_change() {
    let output = stdout(
        r#"record P(x : Int, s : String)
class Counter { public var n : Int = 1 }
function f() : void with Effects {
    let mut (a, xs) := (1, [1, 2])
    let old := xs
    a += 1
    xs = xs + [3]
    print(f"{a} {xs} {old}")
    let p := P(1, "k")
    let mut P(x, s) := p
    x = 5
    s = s + "!"
    print(f"{x} {s} {p}")
    let mut (m, (n, t)) := (Map("a" => 1), (2, "z"))
    let bump := () => { n = n + 1; m = m.put("b", n) }
    bump()
    bump()
    t = t * 3
    print(f"{m} {n} {t}")
    let mut (counter, c) := (Counter(), 2)
    c = c + counter.n
    counter.n = 7
    print(f"{counter.n} {c}")
    for (i in 0..2) {
        let mut (k, w) := (i, "w")
        k = k * 2
        w = w + k.text()
        print(w)
    }
}
f()
let mut (q, r) := (1, "top")
q += 4
r = r + "s"
print(f"{q} {r}")
"#,
    );
    assert_eq!(
        output,
        "2 [1, 2, 3] [1, 2]\n5 k! P(x = 1, s = k)\nMap(a => 1, b => 4) 4 zzz\n7 3\nw0\nw2\n5 tops\n"
    );
}

#[test]
fn an_answer_outlives_the_value_it_was_read_from() {
    assert_eq!(
        printed_by_file(include_str!(
            "../testdata/language/answers_from_short_lived_values.kes"
        )),
        "true\ntrue\ntrue\ntrue\ntrue\ntrue\ntrue\nif\n9\ni4\n2\n\
         [2, 3]\n[1, 2, 3]\n[i1, i2, i3]\n2\ntrue\nSome(2)\n6\n[3, 2, 1]\n([2, 3], [1])\n\
         [2, 3]\n2\n3\nSome(4)\n"
    );
}

#[test]
fn a_list_becomes_a_set_or_a_map() {
    assert_eq!(
        printed_by_file(
            r#"
print([3, 1, 3].toSet().length())
print((0..5).toSet().contains(4))
print([1, 2, 3].map(x => x % 2).toSet().length())
print(Array(3, "a").toSet().length())
let ages := ["Ada", "Bo"].zip([36, 41]).toMap()
print(ages.get("Bo"))
print(ages.entries().toMap() == ages)
print([("a", 1), ("a", 2)].toMap().get("a"))
let empty : Map[String, Int] = [].toMap()
print(empty.length())
"#
        ),
        "2\ntrue\n2\n1\nSome(41)\ntrue\nSome(2)\n0\n"
    );
}

#[test]
fn an_escape_names_any_character() {
    assert_eq!(
        stdout(
            r#"
print("caf\u{e9} \u{1F600} \u{41}\u03bb")
let n := 3
print(f"\u{2713} {n} \u{1f44d}")
print("\u{1F600}" == "\ud83d\ude00")
print("""
    \u{41}{n}
    """)
"#
        ),
        "café 😀 Aλ\n✓ 3 👍\ntrue\nA{n}\n"
    );
    for text in [
        "\\u{}",
        "\\u{110000}",
        "\\u{d800}",
        "\\u{12",
        "\\u{0000041}",
    ] {
        let module = check_source("test.kes", format!("print(\"{text}\")\n"));
        assert_eq!(module.checked.diagnostics.len(), 1, "{text}");
        assert_eq!(
            module.checked.diagnostics[0].code, "E_STRING_ESCAPE",
            "{text}"
        );
    }
}
