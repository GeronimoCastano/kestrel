//! Loop invariants, `ensures` and `@verified`: what a proof settles, what the
//! program still checks, and false promises that must fail.

use std::process::Command;

fn kestrel(text: &str, command: &str) -> (bool, String) {
    let name = format!(
        "kestrel-verified-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let folder = std::env::temp_dir().join(name.replace(['(', ')'], ""));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("main.kes");
    std::fs::write(&path, text).unwrap();
    let mut run = Command::new(env!("CARGO_BIN_EXE_kestrel"));
    run.arg(command);
    match command {
        "check" => run.arg("--trusted"),
        "run" => run.arg("--no-trace"),
        _ => run.arg("--emit-c").arg(folder.join("main.c")),
    };
    let output = run.arg(&path).output().unwrap();
    let mut shown = [output.stdout, output.stderr].concat();
    if command == "build" {
        shown.extend(std::fs::read(folder.join("main.c")).unwrap_or_default());
    }
    std::fs::remove_dir_all(&folder).ok();
    let shown = String::from_utf8_lossy(&shown).into_owned();
    (output.status.success(), shown)
}

/// The kernel accepts every promise, and the program prints this.
fn proves(text: &str, printed: &str) {
    let (fine, shown) = kestrel(text, "check");
    assert!(fine && !shown.contains(": trusted "), "{shown}");
    let (fine, shown) = kestrel(text, "run");
    assert!(fine, "{shown}");
    assert_eq!(shown, printed);
}

fn refuses(text: &str, code: &str) {
    let (fine, shown) = kestrel(text, "check");
    assert!(!fine && shown.contains(code), "{text}\n{shown}");
}

const TOTAL: &str = "@verified
function total(xs : List[Int]) : Int ensures result == xs.sum() {
    let mut s := 0
    for (i in range(xs.length())) {
        invariant s == xs[:i].sum()
        s = s + xs[i]
    }
    s
}
";

#[test]
fn a_loop_keeps_its_promise() {
    proves(&format!("{TOTAL}print(total([1, 2, 3]))\n"), "6\n");
}

#[test]
fn a_proved_promise_has_no_run_time_check() {
    let (_, proved) = kestrel(&format!("{TOTAL}print(total([1]))\n"), "build");
    assert!(!proved.contains("Loop invariant failed"));
    let weaker = TOTAL
        .replace("@verified\n", "")
        .replace("== xs[:i]", ">= 0 || s == xs[:i]");
    let (_, checked) = kestrel(&format!("{weaker}print(total([1]))\n"), "build");
    assert!(checked.contains("Loop invariant failed"), "{checked}");
}

#[test]
fn a_changed_total_is_refused() {
    for (from, to) in [
        // A wrong start, a wrong round, a wrong promise and an early end.
        ("let mut s := 0", "let mut s := 1"),
        ("s + xs[i]", "s + xs[i] + 1"),
        ("s = s + xs[i]", "s = xs[i]"),
        ("result == xs.sum()", "result == xs.sum() + 1"),
        ("range(xs.length())", "range(1, xs.length())"),
        ("s = s + xs[i]", "if i > 3 { break }; s = s + xs[i]"),
        ("s = s + xs[i]", "if i > 3 { continue }; s = s + xs[i]"),
        ("s = s + xs[i]", "if i > 3 { return 0 }; s = s + xs[i]"),
        ("        invariant s == xs[:i].sum()\n", ""),
        ("s == xs[:i].sum()", "s == xs[:i + 1].sum()"),
    ] {
        assert!(TOTAL.contains(from));
        refuses(&TOTAL.replacen(from, to, 1), "E_VERIFY_UNPROVED");
    }
}

#[test]
fn a_sort_with_a_loop_is_proved() {
    let sort = include_str!("../testdata/language/verified_sort.kes");
    proves(sort, "[1, 2, 3, 4, 9]\n[]\n");
    // Each of these returns a list that breaks one of the two promises.
    for (from, to) in [
        ("out = insert(x, out)", "out = [x] + out"),
        ("out = insert(x, out)", "out = insert(x, insert(x, out))"),
        ("out = insert(x, out)", "if x > 3 { out = insert(x, out) }"),
    ] {
        assert!(sort.contains(from));
        refuses(&sort.replacen(from, to, 1), "E_VERIFY_UNPROVED");
    }
}

#[test]
fn other_loops_and_branches() {
    proves(
        "@verified
function biggest(a : Int, b : Int) : Int ensures result >= a && result >= b {
    if a > b { a } else { b }
}
@verified
function countdown(n : Int) : Int or Error requires n >= 0 ensures result == 0 {
    let mut k := n
    while k > 0 {
        invariant k >= 0
        k = k - 1
    }
    k
}
@verified
function doubled(xs : List[Int]) : List[Int] ensures result == xs.map(x => x * 2).toList() {
    let mut out : List[Int] := []
    for ((i, x) in xs.enumerate()) {
        invariant out == xs[:i].map(y => y * 2).toList()
        out = out + [x * 2]
    }
    out
}
@verified
function steps(n : Int) : Int ensures n < 0 || result == n {
    let mut s := 0
    for (i in 0..n) {
        invariant s == i
        s = s + 1
    }
    s
}
@verified
function orZero(x : Option[Int]) : Int ensures result == 0 || x != None {
    match x { Some(v) => v, None => 0 }
}
print(biggest(3, 9))
print(countdown(4)?)
print(doubled([1, 2]))
print(steps(5))
print(orZero(None))
",
        "9\n0\n[2, 4]\n5\n0\n",
    );
}

#[test]
fn what_a_loop_does_is_not_forgotten() {
    // The range may be empty, an inner loop changes `s`, and `break` leaves early.
    for body in [
        "for (i in range(n)) { invariant s == i; s = s + 1 }",
        "for (i in range(n)) { for (j in range(n)) { s = s + 1 } }; s = s + n",
        "while s < n { invariant s <= n || n < 0; if s == 2 { break }; s = s + 1 }",
        "while s != n { s = s + 1; break }",
    ] {
        refuses(
            &format!(
                "@verified\nfunction f(n : Int) : Int ensures result == n {{\n    let mut s := 0\n    {body}\n    s\n}}\n"
            ),
            "E_VERIFY_UNPROVED",
        );
    }
}

#[test]
fn a_promise_of_another_function_counts_only_after_its_call() {
    let small = "function small(n : Int) : Int ensures result >= 1 {
    if n > 1 { n } else { 1 }
}
";
    proves(
        &format!(
            "{small}@verified\nfunction f(n : Int) : Int ensures result >= 2 {{\n    let k := small(n)\n    k + 1\n}}\nprint(f(-5))\n"
        ),
        "2\n",
    );
    // This never returns, so a call that may not run says nothing.
    let never = "function never(n : Int) : Bool ensures false { never(n) }\n";
    refuses(
        &format!(
            "{never}@verified\nfunction f(a : Bool) : Int ensures result == 5 {{\n    if a && never(1) {{ 5 }} else {{ 4 }}\n}}\n"
        ),
        "E_VERIFY_UNSUPPORTED",
    );
    refuses(
        &format!("{never}theorem oops() : 1 = 2 by {{ auto }}\n"),
        "E_PROOF_AUTO",
    );
}

#[test]
fn a_step_in_a_body_is_proved() {
    proves(
        "@verified
function square(n : Int) : Int ensures result >= 0 {
    have h : n * n >= 0 by { arith }
    n * n
}
print(square(-3))
",
        "9\n",
    );
    refuses(
        "function f(n : Int) : Int {
    have h : n > 0 by { arith }
    n
}
",
        "E_PROOF_ARITH",
    );
    for proof in ["sorry", "exact fake()"] {
        refuses(
            &format!(
                "axiom fake() : 1 = 2\n@verified\nfunction f() : Int ensures result == 2 {{\n    have h : 1 = 2 by {{ {proof} }}\n    1\n}}\n"
            ),
            "E_VERIFY_STEP",
        );
    }
}

#[test]
fn a_claim_with_forall_has_to_be_proved() {
    // No program can check it, so it is an error without `@verified` too.
    let f = "function f(n : Int) : Int ensures forall k : Int, k * result = 0 { 0 }\n";
    proves(&format!("{f}print(f(1))\n"), "0\n");
    refuses(&f.replace("{ 0 }", "{ n }"), "E_VERIFY_UNPROVED");
    refuses(
        "class Holder(public final n : Int) {
    public function f() : Int ensures forall k : Int, k = 0 { this.n }
}
",
        "E_VERIFY_CONTEXT",
    );
    refuses(
        "for (i in range(3)) {\n    invariant forall k : Int, k = 0\n    print(i)\n}\n",
        "E_VERIFY_CONTEXT",
    );
}

#[test]
fn an_unproved_invariant_is_checked_while_the_program_runs() {
    let text = "function f(n : Int) : Int ensures result >= 0 {
    let mut s := 0
    for (i in range(n)) {
        invariant s < 3
        s = s + 1
    }
    s
}
print(f(2))
print(f(9))
";
    let (fine, shown) = kestrel(text, "run");
    assert!(!fine && shown.starts_with("2\n"), "{shown}");
    assert!(shown.contains("Loop invariant failed: s < 3"), "{shown}");
    refuses(&format!("@verified\n{text}"), "E_VERIFY_UNPROVED");
}

#[test]
fn invariants_and_marks_have_their_place() {
    refuses(
        "function f(n : Int) : Int {\n    invariant n == n\n    n\n}\n",
        "E_INVARIANT_CONTEXT",
    );
    refuses(
        "function f(n : Int) : Int {\n    while n > 0 {\n        print(n)\n        invariant n > 0\n    }\n    n\n}\n",
        "E_INVARIANT_CONTEXT",
    );
    refuses("@verified\nclass A(final n : Int)\n", "E_ATTRIBUTE_CONTEXT");
    refuses(
        "@verified\nfunction f(n : Int) : Int { n }\n",
        "E_VERIFY_UNSUPPORTED",
    );
    // What a program prints or computes in floating point stays outside.
    refuses(
        "@verified\nfunction f(x : double) : double ensures result == x { x }\n",
        "E_VERIFY_UNSUPPORTED",
    );
    refuses(
        "@verified\nfunction f(n : Int) : Int ensures result == n {\n    let mut s := n\n    let bump := () => { s = s + 1 }\n    s\n}\n",
        "E_VERIFY_UNSUPPORTED",
    );
}

#[test]
fn a_loop_that_a_pattern_ends_is_not_a_proof() {
    for promise in ["result == 5", "result == 4"] {
        refuses(
            &format!(
                "@verified\nfunction f(n : Int) : Int ensures {promise} {{\n    let mut k := 0\n    while let Some(x) := Some(k) {{\n        invariant k >= 0\n        break\n    }}\n    4\n}}\n"
            ),
            "E_VERIFY_UNSUPPORTED",
        );
    }
}

/// `while true` ends only from inside, so nothing after it needs a value or a proof.
#[test]
fn an_endless_loop_is_followed_to_its_returns() {
    let up = "@verified
function up(n : Int) : Int ensures result > n {
    let mut i := n
    while true {
        invariant i >= n
        i = i + 1
        if i > n { return i }
    }
}
";
    proves(&format!("{up}print(up(3))\n"), "4\n");
    let early = up.replace("i = i + 1\n        if i > n", "if i >= n");
    refuses(&early, "E_VERIFY_UNPROVED");
    let left = up
        .replace("if i > n { return i }", "if i > n { break }")
        .replace("    }\n}", "    }\n    n\n}");
    refuses(&left, "E_VERIFY_UNPROVED");
    // A promise that only a function without an end keeps proves nothing elsewhere.
    let never = "function spin(n : Int) : Int { while true { } }\n";
    refuses(
        &format!("{never}theorem bad() : spin(0) = spin(0) + 1 by {{ rfl }}\n"),
        "E_PROOF_OPAQUE",
    );
}
