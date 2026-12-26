//! The methods of a List on every other Iterable, the methods that change an Array, a MutMap or a
//! MutSet, and what an unknown member suggests. `check` and `build` must agree on each form.
use kestrel::{
    core,
    modules::{ProjectCheck, check_path},
    native::{self, TemporaryDirectory},
};
use std::process::Command;

const CLASS: &str = "class C {\n    public var n : Int\n    new(n : Int) { this.n = n }\n}\n";
const ENDLESS: &str = r#"class Forever {
    has Iterable
    new() {}
    public function items() : Steps = Steps()
}
class Steps {
    has Iterator
    private var at : Int = 0
    public mut function next() : Option[Int] {
        this.at += 1
        Some(this.at)
    }
}
"#;

/// Checks the program with the standard library beside it, as `kestrel run` does.
fn checked(source: &str, dir: &TemporaryDirectory) -> ProjectCheck {
    let file = dir.path().join("test.kes");
    std::fs::write(&file, source).unwrap();
    check_path(&file, dir.path()).unwrap()
}

/// What the program prints, and whether it ended well.
fn run(source: &str) -> (String, bool) {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let project = checked(source, &dir);
    assert!(
        project.is_ok(),
        "{}\n{source}",
        project.render_diagnostics()
    );
    let program = core::lower(&project).unwrap_or_else(|errors| panic!("{errors:#?}\n{source}"));
    let binary = dir.path().join("program");
    native::build(&program, &binary).unwrap();
    let output = Command::new(&binary).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (
        String::from_utf8(text).unwrap().replace("\r\n", "\n"),
        output.status.success(),
    )
}

/// Runs one program with a line for each case and compares what each prints.
fn prints(start: &str, cases: &[(&str, &str)]) {
    let lines: String = cases
        .iter()
        .map(|(code, _)| format!("print({code})\n"))
        .collect();
    let (output, ok) = run(&format!("{start}{lines}"));
    assert!(ok, "{output}");
    let found: Vec<_> = output.lines().collect();
    assert_eq!(found.len(), cases.len(), "{output}");
    for ((code, expected), found) in cases.iter().zip(found) {
        assert_eq!(found, *expected, "{code}");
    }
}

fn refuses(source: &str, words: &str) {
    let dir = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let found = checked(source, &dir).render_diagnostics();
    assert!(
        found.contains(words),
        "{words} expected:\n{found}\n{source}"
    );
}

#[test]
fn a_lazy_sequence_has_the_methods_of_a_list() {
    prints(
        "let xs := [3, 1, 2]\n",
        &[
            ("xs.map(x => x + 1).sorted()", "[2, 3, 4]"),
            ("xs.map(x => x + 1).sorted(key = x => -x)", "[4, 3, 2]"),
            ("xs.filter(x => x > 1).reversed()", "[2, 3]"),
            ("xs.filter(x => x > 1).length()", "2"),
            ("xs.map(x => x * 2).count(x => x > 2)", "2"),
            ("xs.map(x => x * 2).take(2)", "[6, 2]"),
            ("xs.map(x => x * 2).take(0)", "[]"),
            ("xs.map(x => x * 2).take(-1)", "[]"),
            ("xs.map(x => x * 2).take(9)", "[6, 2, 4]"),
            ("xs.map(x => x * 2).drop(1)", "[2, 4]"),
            ("xs.filter(x => x != 1).inserted(0, 1)", "[1, 3, 2]"),
            ("xs.inserted(1, 9)", "[3, 9, 1, 2]"),
            ("xs.inserted(3, 9)", "[3, 1, 2, 9]"),
            ("xs.inserted(8, 9)", "[3, 1, 2, 9]"),
            ("xs.inserted(-2, 9)", "[9, 3, 1, 2]"),
            ("[].inserted(0, 9)", "[9]"),
            ("xs.map(x => x * 2).contains(6)", "true"),
            ("xs.map(x => x * 2).contains(5)", "false"),
            ("xs.map(x => x * 2).index(4)", "Some(2)"),
            ("xs.map(x => x * 2).get(1)", "Some(2)"),
            ("xs.map(x => x * 2).find(x => x < 5)", "Some(2)"),
            ("xs.map(x => x * 2).find(x => x < 0)", "None"),
            ("xs.map(x => x * 2).findIndex(x => x < 5)", "Some(1)"),
            ("xs.map(x => x * 2).findIndex(x => x < 0)", "None"),
            ("xs.map(x => x * 2).takeWhile(x => x > 2)", "[6]"),
            ("xs.map(x => x * 2).dropWhile(x => x > 2)", "[2, 4]"),
            ("xs.map(x => x % 2).distinct()", "[1, 0]"),
            ("xs.map(x => x * 2).partition(x => x > 2)", "([6, 4], [2])"),
            ("xs.map(x => x * 2).chunks(2)", "[[6, 2], [4]]"),
            (
                "xs.map(x => x * 2).flatMap(x => [x, -x])",
                "[6, -6, 2, -2, 4, -4]",
            ),
            ("xs.map(x => x % 2).groupBy(x => x > 0).length()", "2"),
            ("xs.map(x => f\"n{x}\").sorted().join(\",\")", "n1,n2,n3"),
        ],
    );
}

#[test]
fn every_other_iterable_has_them_too() {
    prints(
        "let changing := MutSet[Int]()\nchanging.add(4)\nchanging.add(2)\nlet m := Map(\"b\" => 1, \"a\" => 2)\nlet w := Map(\"k\" => [\"x\", \"y\"])\n",
        &[
            ("(0..4).reversed()", "[3, 2, 1, 0]"),
            ("(1..=5).chunks(2)", "[[1, 2], [3, 4], [5]]"),
            ("Set(3, 1, 2).sorted()", "[1, 2, 3]"),
            ("changing.sorted()", "[2, 4]"),
            ("SortedSet(3, 1).take(1)", "[1]"),
            ("[5, 6, 7].toArray().reversed()", "[7, 6, 5]"),
            ("\"hello\".chars().take(2)", "[h, e]"),
            ("m.sorted()", "[(a, 2), (b, 1)]"),
            ("m.sorted(key = p => p[1])", "[(b, 1), (a, 2)]"),
            ("m.find(p => p[1] == 2)", "Some((a, 2))"),
            ("m.toList().length()", "2"),
            ("[p for p in m].length()", "2"),
            ("m.toArray().length()", "2"),
            ("m.minBy(p => p[1])", "Some((b, 1))"),
            ("w.first()", "Some((k, [x, y]))"),
            ("w.toList()", "[(k, [x, y])]"),
        ],
    );
}

#[test]
fn a_method_stops_when_it_knows_the_answer() {
    prints(
        ENDLESS,
        &[
            ("Forever().take(4)", "[1, 2, 3, 4]"),
            ("Forever().map(x => x * x).take(3)", "[1, 4, 9]"),
            ("Forever().find(x => x % 7 == 0)", "Some(7)"),
            ("Forever().findIndex(x => x > 7)", "Some(7)"),
            ("Forever().contains(12)", "true"),
            (
                "Forever().filter(x => x % 2 == 0).takeWhile(x => x < 9)",
                "[2, 4, 6, 8]",
            ),
            ("(0..1_000_000_000_000).take(2)", "[0, 1]"),
        ],
    );
}

#[test]
fn items_that_cannot_be_copied_stay_with_their_owner() {
    prints(
        &format!("{CLASS}let xs := [C(3), C(1), C(2)]\nlet a := Array.generate(3, i => C(i))\n"),
        &[
            ("xs.filter(c => c.n > 1).length()", "2"),
            (
                "xs.filter(c => c.n > 1).take(1).map(c => c.n).toList()",
                "[3]",
            ),
            (
                "match xs.filter(c => c.n > 1).find(c => c.n < 3) { Some(c) => c.n, None => 0 }",
                "2",
            ),
            (
                "[1, 2, 3].map(n => C(n)).drop(1).map(c => c.n).toList()",
                "[2, 3]",
            ),
            ("a.count(c => c.n > 0)", "2"),
            ("a.findIndex(c => c.n > 1)", "Some(2)"),
            (
                "xs.inserted(1, C(7)).map(c => c.n).toList()",
                "[3, 7, 1, 2]",
            ),
        ],
    );
    for method in ["take(1)", "reversed()", "sorted(key = c => c.n)", "drop(1)"] {
        refuses(
            &format!("{CLASS}let a := Array.generate(2, i => C(i))\nlet b := a.{method}\n"),
            "E_MOVE_BORROWED",
        );
    }
    refuses(
        &format!(
            "{CLASS}let a := Array.generate(3, i => C(i))\nlet c := a.find(c => c.n > 0)\na[1] = C(5)\nprint(c.isSome())\n"
        ),
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn an_array_changes_in_place() {
    prints(
        r#"function changed(change : (mut xs : Array[Int]) -> void) : List[Int] {
    let mut xs := [1, 2, 3].toArray()
    change(xs)
    xs.toList()
}
let cs := Array(0, 0)
"#,
        &[
            ("changed((mut xs) => xs.insert(0, 9))", "[9, 1, 2, 3]"),
            ("changed((mut xs) => xs.insert(1, 9))", "[1, 9, 2, 3]"),
            ("changed((mut xs) => xs.insert(3, 9))", "[1, 2, 3, 9]"),
            ("changed((mut xs) => xs.clear())", "[]"),
            ("changed((mut xs) => xs.reverse())", "[3, 2, 1]"),
            ("[1, 2].toArray().contains(2)", "true"),
            ("[1, 2].toArray().contains(5)", "false"),
            ("[1, 2].toArray().remove(0)", "Some(1)"),
            ("[1, 2].toArray().remove(2)", "None"),
            ("[1, 2].toArray().remove(-1)", "None"),
        ],
    );
    let (output, ok) = run("let mut xs := [1, 2].toArray()\nxs.insert(4, 9)\n");
    assert!(!ok && output.contains("index out of range"), "{output}");
    refuses(
        "function f(xs : &Array[Int]) : void = xs.clear()\n",
        "E_MUT_PARAMETER",
    );
}

#[test]
fn a_mutable_map_and_set_give_entries_back() {
    let (output, ok) = run(r#"let m := MutMap[String, Int]()
m.put("a", 1)
m.put("b", 2)
print((m.remove("a"), m.remove("a"), m.length(), m.keys(), m.values(), m.entries()))
m.clear()
print((m.length(), m.contains("b")))
m.put("c", 3)
print(m.entries())
let s := MutSet[Int]()
s.add(1)
s.add(2)
print((s.remove(1), s.remove(1), s.length()))
s.clear()
s.add(7)
print(s.toList())
let fixed := Set(1, 2)
print((fixed.remove(1).toList(), fixed.length(), SortedSet(2, 1).remove(2).toList()))
"#);
    assert!(ok, "{output}");
    assert_eq!(
        output,
        "(true, false, 1, [b], [2], [(b, 2)])\n(0, false)\n[(c, 3)]\n(true, false, 1)\n[7]\n([2], 2, [1])\n"
    );
    refuses(
        "function f(m : &MutMap[Int, Int]) : void = m.clear()\n",
        "E_MUT_PARAMETER",
    );
}

#[test]
fn an_extend_method_can_change_its_receiver() {
    prints(
        "extend Array {\n    public function twice[T : Copy](mut xs : Array[T]) : Int {\n        for (x in xs.toList()) { xs.append(x) }\n        xs.length()\n    }\n}\nlet mut xs := [1, 2].toArray()\n",
        &[("xs.twice()", "4"), ("xs", "[1, 2, 1, 2]")],
    );
    refuses(
        "extend Array {\n    public function both[T](mut xs : Array[T], ys : &Array[T]) : void {}\n}\nlet mut xs := [1].toArray()\nxs.both(xs)\n",
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn an_unknown_member_names_the_one_meant() {
    for (code, hint) in [
        ("[1].push(2)", "xs = xs + [value]"),
        ("[1].insert(0, 2)", "xs.inserted(i, x)"),
        ("[1].insertAt(0, 2)", "xs.inserted(i, x)"),
        ("[1].lenght()", "`length`"),
        ("[1].map(x => x).lenght()", "`length`"),
        ("\"ab\".toUpperCase()", "`toUpper`"),
        ("\"ab\".substring(0, 1)", "text.slice(start, end)"),
        ("[1].size()", "`length`"),
        ("[1].first().unwrap()", "??"),
        ("Set(1).includes(1)", "`contains`"),
    ] {
        refuses(&format!("print({code})\n"), hint);
    }
}
