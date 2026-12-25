//! Record patterns: `P(0, y)`, `P(y = 0, ..)` and `P(..)` wherever a pattern is accepted.
use kestrel::{
    checker::{Checked, check},
    core::{self, Program},
    formatter::format_text,
    modules::{ProjectCheck, check_source},
    native::{self, TemporaryDirectory},
    parse_file,
};
use std::{
    fs,
    io::Write,
    process::{Command, Output, Stdio},
};

fn checked(source: &str) -> Checked {
    check(&parse_file("record.kes", source))
}

fn codes(source: &str) -> Vec<&'static str> {
    checked(source)
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

/// The message and hint of the first diagnostic with `code`, which must be reported.
fn refuses(source: &str, code: &str) -> (String, String) {
    let result = checked(source);
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == code)
        .unwrap_or_else(|| panic!("Expected {code}: {source}\n{:#?}", result.diagnostics));
    (
        diagnostic.message.clone(),
        diagnostic.hint.clone().unwrap_or_default(),
    )
}

fn accepts(source: &str) {
    let result = checked(source);
    assert!(result.is_ok(), "{:#?}", result.diagnostics);
}

/// Runs the files through `kestrel run`, which loads the prelude and standard modules.
/// The first file is `main.kes`.
fn run_files(files: &[(&str, &str)]) -> Output {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    for (name, text) in files {
        fs::write(dir.path().join(name), text).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(dir.path().join("main.kes"))
        .current_dir(dir.path())
        .output()
        .unwrap()
}

fn prints(source: &str, expected: &str) {
    let output = run_files(&[("main.kes", source)]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
}

#[test]
fn positional_named_and_rest_patterns_match_in_declaration_order() {
    prints(
        r#"record P(x : Int, y : Int)
function f(p : P) : Int = match p {
    P(0, 0) => 0,
    P(0, y) => y,
    P(x = a, y = 0) => a * 100,
    P(y = 0, ..) => 1,
    P(..) => 2,
}
print(f(P(0, 0)))
print(f(P(0, 7)))
print(f(P(3, 0)))
print(f(P(-3, 0)))
print(f(P(4, 1)))
"#,
        "0\n7\n300\n-300\n2\n",
    );
}

#[test]
fn named_fields_may_come_in_any_order() {
    prints(
        r#"record P(x : Int, y : Int)
function diff(p : P) : Int = match p {
    P(y = b, x = a) => a - b,
}
let P(y = b, x = a) := P(10, 4)
print(diff(P(10, 4)))
print(a * 10 + b)
"#,
        "6\n104\n",
    );
}

#[test]
fn let_and_let_mut_bind_every_named_field() {
    prints(
        r#"record P(x : Int, y : Int)
let p := P(3, 4)
let P(x, y) := p
let mut P(a, b) := p
let P(x = c, ..) := p
print(x * y + a * b + c)
"#,
        "27\n",
    );
}

#[test]
fn let_with_otherwise_runs_for_a_pattern_that_can_fail() {
    prints(
        r#"record P(x : Int, y : Int)
function first(p : P) : Int {
    let P(0, y) := p otherwise { return -1 }
    y
}
print(first(P(0, 5)))
print(first(P(1, 5)))
"#,
        "5\n-1\n",
    );
}

#[test]
fn let_names_the_irrefutable_and_refutable_record_cases() {
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int {\n    let P(x, y) := p otherwise { return 0 }\n    x + y\n}",
        "E_OTHERWISE_IRREFUTABLE",
    );
    assert!(message.contains("never runs"), "{message}");
    assert!(hint.contains("use a pattern that can fail"), "{hint}");
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nlet p := P(0, 1)\nlet P(0, y) := p\nprint(y)",
        "E_REFUTABLE_BINDING",
    );
    assert!(message.contains("can fail"), "{message}");
    assert!(hint.contains("otherwise"), "{hint}");
}

#[test]
fn if_let_and_list_if_let_bind_the_fields_of_a_matching_record() {
    prints(
        r#"record P(x : Int, y : Int)
function f(p : P) : Int = if let P(x, y) := p { x + y } else { 0 }
function g(p : P) : Int = if let P(0, y) := p { y } else { -1 }
print(f(P(2, 3)))
print(g(P(0, 7)))
print(g(P(1, 7)))
let ps : List[P] = [P(1, 2), P(0, 7), P(5, 0)]
let found := [0, if let P(x, 0) := ps[2] { x }, if let P(x, 0) := ps[0] { x }]
print(found.length())
print(found[1])
"#,
        "5\n7\n-1\n2\n5\n",
    );
}

#[test]
fn for_loops_and_comprehensions_bind_every_record() {
    prints(
        r#"record P(x : Int, y : Int)
let ps : List[P] = [P(1, 2), P(3, 4)]
let mut total := 0
for (P(x, y) in ps) {
    total = total + x * y
}
print(total)
let firsts := [x for P(x, _) in ps]
print(firsts)
"#,
        "14\n[1, 3]\n",
    );
}

#[test]
fn loop_patterns_that_can_fail_are_refused_by_name() {
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nlet ps : List[P] = [P(0, 1)]\nfor (P(0, y) in ps) {\n    print(y)\n}",
        "E_REFUTABLE_LOOP",
    );
    assert!(message.contains("cannot fail"), "{message}");
    assert!(hint.contains("match"), "{hint}");
    refuses(
        "record P(x : Int, y : Int)\nlet ps : List[P] = [P(1, 0)]\nlet xs := [x for P(x, 0) in ps]",
        "E_REFUTABLE_LOOP",
    );
    // A tuple used to run with the wrong items; it is refused the same way now.
    refuses(
        "let pairs : List[(Int, Int)] = [(2, 1), (3, 4)]\nlet xs := [a for (a, 1) in pairs]",
        "E_REFUTABLE_LOOP",
    );
    refuses(
        "let pairs : List[(Int, Int)] = [(0, 1), (2, 3)]\nfor ((0, y) in pairs) {\n    print(y)\n}",
        "E_REFUTABLE_LOOP",
    );
}

#[test]
fn match_requires_every_record_to_be_covered() {
    refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(0, y) => y,\n}",
        "E_MATCH_EXHAUSTIVE",
    );
    accepts(
        "record B(a : Bool, b : Bool)\nfunction f(p : B) : Int = match p {\n    B(true, _) => 1,\n    B(false, _) => 0,\n}\nprint(f(B(true, false)))",
    );
}

#[test]
fn ranges_and_top_level_alternatives_work_in_record_arms() {
    prints(
        r#"record P(x : Int, y : Int)
function f(p : P) : String = match p {
    P(0..10, _) | P(_, 0) => "small or on the x axis",
    P(-5..=-1, y) if y > 0 => "negative x",
    P(_, _) => "other",
}
print(f(P(3, 9)))
print(f(P(8, 0)))
print(f(P(-2, 4)))
print(f(P(20, 4)))
"#,
        "small or on the x axis\nsmall or on the x axis\nnegative x\nother\n",
    );
    refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(0 | 1, _) => 1,\n    P(_, _) => 0,\n}",
        "E_PATTERN_ALT",
    );
}

#[test]
fn guards_see_the_fields_a_record_arm_binds() {
    prints(
        r#"record P(x : Int, y : Int)
function f(p : P) : String = match p {
    P(x = a, ..) if a > 5 => "big",
    P(..) => "small",
}
print(f(P(6, 0)))
print(f(P(5, 0)))
"#,
        "big\nsmall\n",
    );
}

#[test]
fn record_patterns_nest_inside_options_lists_and_tuples() {
    prints(
        r#"record P(x : Int, y : Int)
function a(o : Option[P]) : Int = match o {
    Some(P(x, _)) => x,
    None => -1,
}
function b(ps : List[P]) : Int = match ps {
    [P(x, _), ..rest] => x + rest.length(),
    _ => -2,
}
function c(t : (P, Int)) : Int {
    let (P(x, y), n) := t
    x + y + n
}
print(a(Some(P(4, 0))))
print(a(None))
print(b([P(8, 0), P(1, 1)]))
print(b([]))
print(c((P(1, 2), 3)))
"#,
        "4\n-1\n9\n-2\n6\n",
    );
}

#[test]
fn generic_records_match_their_type_arguments() {
    prints(
        r#"record Pair[A, B](first : A, second : B)
function swap(pr : Pair[Int, String]) : String {
    let Pair(a, b) := pr
    b + a.text()
}
function firstOf(pr : Pair[Option[Int], Pair[Int, Int]]) : Int = match pr {
    Pair(Some(n), Pair(x, _)) => n + x,
    Pair(None, _) => 0,
}
print(swap(Pair(7, "b")))
print(firstOf(Pair(Some(2), Pair(5, 9))))
print(firstOf(Pair(None, Pair(5, 9))))
"#,
        "b7\n7\n0\n",
    );
}

#[test]
fn defaults_and_partial_patterns_leave_fields_out() {
    prints(
        r#"record Config(name : String, retries : Int = 3, verbose : Bool = false)
function describe(c : Config) : String {
    let Config(name = n, verbose = v, ..) := c
    n + (if v { "!" } else { "." })
}
print(describe(Config("svc", 5, true)))
print(describe(Config("db")))
"#,
        "svc!\ndb.\n",
    );
}

#[test]
fn records_with_traits_match_by_their_fields() {
    prints(
        r#"record Tagged(name : String) {
    has Text
    public function text() : String = this.name
}
function tagged(t : Tagged) : String {
    let Tagged(name = n) := t
    n
}
print(tagged(Tagged("ok")))
"#,
        "ok\n",
    );
}

#[test]
fn a_record_and_an_enum_case_may_share_a_name() {
    prints(
        r#"record Jump(height : Int, speed : Int)
enum Move {
    Jump(height : Int, speed : Int)
    Wait
}
function f(m : Move) : Int = match m {
    Jump(h, s) => h * 10 + s,
    Wait => -1,
}
function g(j : Jump) : Int = match j {
    Jump(h, s) => h + s,
}
print(f(Move.Jump(2, 3)))
print(g(Jump(4, 5)))
"#,
        "23\n9\n",
    );
}

#[test]
fn records_in_other_modules_match_by_their_qualified_name() {
    let output = run_files(&[
        (
            "shapes.kes",
            "public record P(x : Int, y : Int)\npublic enum Move {\n    Jump(height : Int, speed : Int)\n    Wait\n}\n",
        ),
        (
            "main.kes",
            r#"import shapes
function f(p : shapes.P) : Int = match p {
    shapes.P(0, y) => y,
    shapes.P(x = a, y = b) => a + b,
}
let shapes.P(x, y) := shapes.P(3, 4)
print(x * y)
print(f(shapes.P(0, 9)))
print(f(shapes.P(1, 9)))
function g(m : shapes.Move) : Int = match m {
    shapes.Move.Jump(h, s) => h + s,
    shapes.Move.Wait => 0,
}
print(g(shapes.Move.Jump(2, 5)))
"#,
        ),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "12\n9\n10\n7\n");
}

#[test]
fn a_selective_import_matches_the_record_by_name() {
    let output = run_files(&[
        ("shapes.kes", "public record P(x : Int, y : Int)\n"),
        (
            "main.kes",
            "import shapes.{P}\nlet P(x = a, y = b) := P(10, 4)\nprint(a - b)\n",
        ),
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "6\n");
}

#[test]
fn an_unexported_record_is_refused_by_name() {
    let output = run_files(&[
        ("priv.kes", "record Hidden(a : Int)\n"),
        (
            "main.kes",
            "import priv\nlet priv.Hidden(a) := priv.Hidden(3)\nprint(a)\n",
        ),
    ]);
    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("E_NAMESPACE_MEMBER"), "{errors}");
}

#[test]
fn a_private_field_cannot_be_matched_where_field_access_is_refused() {
    let source = "record Local(x : Int) { private var secret : Int = 4 }\nlet Local(x = n, ..) := Local(7)\nlet Local(x = m, secret = s) := Local(8)\nprint(m + s)\n";
    let (message, hint) = refuses(source, "E_MEMBER_PRIVATE");
    assert!(message.contains("`secret`"), "{message}");
    assert!(hint.contains("`..`"), "{hint}");
    let output = run_files(&[
        (
            "acct.kes",
            "public record Acct(owner : String) {\n    private var balance : Int = 0\n}\n",
        ),
        (
            "main.kes",
            "import acct\nlet acct.Acct(owner = o, ..) := acct.Acct(\"ana\")\nprint(o)\nlet acct.Acct(balance = b, ..) := acct.Acct(\"bo\")\nprint(b)\n",
        ),
    ]);
    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("error[E_MEMBER_PRIVATE]"), "{errors}");
    assert!(!errors.contains("`owner`"), "{errors}");
}

#[test]
fn unknown_and_repeated_fields_are_named_with_the_valid_names() {
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(z = 1, ..) => 0,\n    P(..) => 1,\n}",
        "E_PATTERN_CASE",
    );
    assert!(message.contains("has no field named `z`"), "{message}");
    assert!(hint.contains("`x`, `y`"), "{hint}");
    let (message, _) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(x = 1, x = 2, ..) => 0,\n    P(..) => 1,\n}",
        "E_PATTERN_CASE",
    );
    assert!(message.contains("names field `x` twice"), "{message}");
}

#[test]
fn wrong_counts_and_missing_fields_are_named() {
    let (message, _) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(0, 1, 2) => 0,\n    P(..) => 1,\n}",
        "E_PATTERN_ARITY",
    );
    assert!(message.contains("this pattern gives 3"), "{message}");
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(0) => 0,\n    P(..) => 1,\n}",
        "E_PATTERN_ARITY",
    );
    assert!(message.contains("2 fields"), "{message}");
    assert!(hint.contains("end with `..`"), "{hint}");
    let (message, hint) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(y = 1) => 0,\n    P(..) => 1,\n}",
        "E_PATTERN_ARITY",
    );
    assert!(message.contains("leaves out `x`"), "{message}");
    assert!(hint.contains("`..`"), "{hint}");
}

#[test]
fn rest_comes_last_and_binds_no_name() {
    let (message, _) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(.., y) => y,\n}",
        "E_PATTERN_REST",
    );
    assert!(message.contains("must come last"), "{message}");
    let (message, _) = refuses(
        "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n    P(..r) => 0,\n}",
        "E_PATTERN_REST",
    );
    assert!(message.contains("binds no name"), "{message}");
}

#[test]
fn another_record_or_a_class_is_refused_without_cascading_errors() {
    let result = codes(
        "record P(x : Int, y : Int)\nrecord Q(x : Int, y : Int)\nfunction f(q : Q) : Int = match q {\n    P(x, y) => x,\n}",
    );
    assert!(result.contains(&"E_PATTERN_CASE"), "{result:?}");
    assert!(!result.contains(&"E_UNKNOWN_NAME"), "{result:?}");
    let result = codes(
        "class C {\n    public final x : Int\n    new(x : Int) { this.x = x }\n}\nfunction f(c : C) : Int = match c {\n    C(x, _) => x,\n}",
    );
    assert!(result.contains(&"E_PATTERN_CASE"), "{result:?}");
    assert!(!result.contains(&"E_UNKNOWN_NAME"), "{result:?}");
    let (message, hint) = refuses(
        "class C {\n    public final x : Int\n    new(x : Int) { this.x = x }\n}\nfunction f(c : C) : Int = match c {\n    C(x, _) => x,\n}",
        "E_PATTERN_CASE",
    );
    assert!(message.contains("is a class, not a record"), "{message}");
    assert!(hint.contains("Only a record"), "{hint}");
}

#[test]
fn enum_cases_refuse_rest_because_they_name_every_payload() {
    let (message, hint) = refuses(
        "enum Move {\n    Jump(height : Int, speed : Int)\n    Wait\n}\nfunction f(m : Move) : Int = match m {\n    Jump(height = h, ..) => h,\n    Wait => 0,\n}",
        "E_PATTERN_REST",
    );
    assert!(message.contains("names every payload"), "{message}");
    assert!(hint.contains("record"), "{hint}");
}

#[test]
fn a_theorem_that_matches_a_record_is_refused_by_name() {
    let (message, _) = refuses(
        "record P(x : Int, y : Int)\ntheorem swapped(p : P) : (match p { P(x, y) => x + y }) = (match p { P(x, y) => y + x }) { rfl }",
        "E_PROOF_UNSUPPORTED",
    );
    assert!(message.contains("record patterns"), "{message}");
    let result = codes(
        "record P(x : Int, y : Int)\nfunction sum(p : P) : Int = match p { P(x, y) => x + y }\ntheorem t(p : P) : sum(p) = sum(p) { rfl }",
    );
    assert!(result.contains(&"E_PROOF_OPAQUE"), "{result:?}");
}

#[test]
fn empty_one_field_and_unicode_records_match() {
    prints(
        r#"record Empty()
record One(v : Int)
record Uni(héllo : Int, naïve : String)
function e(v : Empty) : Int = match v {
    Empty() => 1,
}
function o(x : One) : Int = match x {
    One(-1) => 0,
    One(n) => n,
}
function u(v : Uni) : String = match v {
    Uni(héllo = h, naïve = n) => n + h.text(),
}
print(e(Empty()))
print(o(One(-1)))
print(o(One(-4)))
print(u(Uni(7, "ça")))
"#,
        "1\n0\n-4\nça7\n",
    );
}

#[test]
fn owned_record_fields_move_borrow_and_drop_without_sanitizer_errors() {
    let program = lower_native(
        r#"class Label {
    public final value : String
    new(move value : String) { this.value = value }
}
record Holder(label : Label, count : Int)
record Named(name : String, tags : List[String])
record Pair(left : String, right : String)
function take(move h : Holder) : String {
    let Holder(label = l, count = n) := h
    l.value + n.text()
}
function discard(move h : Holder) : Int {
    let Holder(count = n, ..) := h
    n
}
function borrow(h : Holder) : String = match h {
    Holder(label = l, ..) => l.value,
}
function names(people : List[Named]) : String {
    let mut out := ""
    for (Named(name, tags) in people) {
        out = out + name + tags.length().text()
    }
    out
}
function swap(move p : Pair) : Pair {
    let Pair(left, right) := p
    Pair(right, left)
}
print(take(Holder(Label("a" + "b"), 3)))
print(discard(Holder(Label("c" + "d"), 4)).text())
let h := Holder(Label("e" + "f"), 5)
print(borrow(h))
print(take(h))
print(names([Named("x" + "y", ["p", "q"]), Named("z", [])]))
let s := swap(Pair("l" + "1", "r" + "2"))
print(s.left + s.right)
let Holder(label = w, ..) := Holder(Label("t" + "u"), 0)
print(w.value)
"#,
    );
    assert_eq!(
        sanitized_output(&program),
        b"ab3\n4\nef\nef5\nxy2z0\nr2l1\ntu\n"
    );
}

fn lower_native(source: &str) -> Program {
    let project = ProjectCheck {
        modules: vec![check_source("native.kes", source)],
    };
    assert!(project.is_ok(), "{}", project.render_diagnostics());
    core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}\n{source}"))
}

/// Builds the program with clang's AddressSanitizer and UndefinedBehaviorSanitizer and
/// returns its stdout. Each run must finish without a sanitizer report.
fn sanitized_output(program: &Program) -> Vec<u8> {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let source = dir.path().join("program.c");
    let binary = native::executable_path(&dir.path().join("checked"));
    fs::write(&source, native::emit_c(program).unwrap()).unwrap();
    let built = Command::new("clang")
        .args([
            "-std=c11",
            "-O1",
            "-g",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=undefined",
            "-Wno-unused-function",
        ])
        .args(native::thread_flags())
        .arg(&source)
        .args(&program.c_sources)
        .args(
            program
                .c_include_dirs
                .iter()
                .flat_map(|d| [std::ffi::OsStr::new("-I"), d.as_os_str()]),
        )
        .args(program.c_libraries.iter().map(|name| format!("-l{name}")))
        .args(native::system_libraries())
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(&binary)
        .env("ASAN_OPTIONS", "detect_leaks=0")
        .envs(native::sanitizer_runtime_path().map(|path| ("PATH", path)))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{:?}: {}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    run.stdout
}

#[test]
fn the_formatter_keeps_record_patterns_and_is_idempotent() {
    let source = "record P(x : Int, y : Int)\nfunction f(p : P) : Int = match p {\n  P(0,y)=>y,\n  P( x = a , y = b ) if a > 0=>a+b,\n  P(y = 0, ..) => 1,\n  P(..) => 2,\n}\n";
    let once = format_text(source).unwrap();
    assert!(once.contains("    P(0, y) => y,\n"), "{once}");
    assert!(
        once.contains("    P(x = a, y = b) if a > 0 => a + b,\n"),
        "{once}"
    );
    assert!(once.contains("    P(y = 0, ..) => 1,\n"), "{once}");
    assert!(once.contains("    P(..) => 2,\n"), "{once}");
    assert_eq!(format_text(&once).unwrap(), once);
}

#[test]
fn the_session_evaluates_record_patterns() {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("session")
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(
            b"record P(x : Int, y : Int)\nlet p := P(3, 4)\nlet P(x, y) := p\nx * y\nlet P(x = a, ..) := p\na\n",
        )
        .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "12\n3\n");
}

#[test]
fn the_syntax_reference_example_for_records_runs() {
    let syntax = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/SYNTAX.md")).unwrap();
    let section = syntax
        .split("\n## Matching\n")
        .nth(1)
        .and_then(|rest| rest.split("\n## ").next())
        .expect("SYNTAX.md has a Matching section");
    let example = section
        .split("```kestrel\n")
        .skip(1)
        .map(|block| block.split("```").next().unwrap())
        .find(|block| block.contains("record "))
        .expect("the Matching section has a record example");
    // Every `print` line in the example says what it prints, as `// prints: ...`.
    let expected = example
        .lines()
        .filter(|line| line.contains("print("))
        .map(|line| {
            line.split_once("// prints: ")
                .expect("every print in the example says what it prints")
                .1
        })
        .collect::<Vec<_>>()
        .join("\n");
    let output = run_files(&[("main.kes", example)]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{expected}\n")
    );
}

#[test]
fn a_refused_record_pattern_fails_the_run_with_its_named_diagnostic() {
    let output = run_files(&[(
        "main.kes",
        "record P(x : Int, y : Int)\nlet P(x, y, z) := P(1, 2)\nprint(x)\n",
    )]);
    assert!(!output.status.success());
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("error[E_PATTERN_ARITY]"), "{errors}");
    assert!(errors.contains("hint:"), "{errors}");
}

#[test]
fn the_names_of_a_pattern_keep_their_values_when_the_owner_changes() {
    let program = lower_native(include_str!(
        "../testdata/language/pattern_names_keep_values.kes"
    ));
    assert_eq!(
        String::from_utf8(sanitized_output(&program)).unwrap(),
        "a1 a1\nb1 2 3 b1 2 3\na1 a1\na1 a1\nc1 c1\nd1\nd1x\nd1xx\ne1 1 e1 1\nf1 f1\ng1 g1\n"
    );
}

#[test]
fn a_pattern_name_for_a_part_that_moves_keeps_its_owner_unchanged() {
    for change in [
        "match o { Some(b) => { o = None; print(b.name) }, None => {} }",
        "if let Some(b) := o { o = None; print(b.name) }",
    ] {
        let source = format!(
            "class Big(public var name : String) {{}}\nlet mut o := Some(Big(\"a\"))\n{change}\n"
        );
        let checked = check_source("native.kes", &source);
        assert!(
            checked
                .checked
                .diagnostics
                .iter()
                .any(|found| found.code == "E_BORROW_CONFLICT"),
            "{change}"
        );
    }
}
