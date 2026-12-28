//! Regressions for the bugs and features that followed audit/RELEASE-REVIEW-2026-11-15.md:
//! library validation, parent construction, copyable immutable enums, comparison
//! operators, exported extensions, text and binary data, error context, and the
//! ownership and tail-call holes found while checking them.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

fn run(source: &str, files: &[(&str, &str)], command: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    std::fs::write(directory.path().join("main.kes"), source).unwrap();
    for (name, text) in files {
        std::fs::write(directory.path().join(name), text).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg(command)
        .arg("main.kes")
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str, files: &[(&str, &str)]) -> String {
    let output = run(source, files, "run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn refused(source: &str, code: &str) {
    let output = run(source, &[], "check");
    let text = String::from_utf8_lossy(&output.stdout).to_string()
        + &String::from_utf8_lossy(&output.stderr);
    assert!(text.contains(code), "expected {code}:\n{source}\n{text}");
}

#[test]
fn decoders_return_errors_for_malformed_bytes() {
    assert_eq!(
        stdout(
            r####"import std.encoding
for (s in ["c080", "e08080", "eda080", "f4908080", "ff808080", "c3a9"]) {
 print(s + " => " + (match encoding.hexDecode(s) { RuntimeError.Message(m) => "ERROR " + m, v => f"{v:?}", _ => "ERROR" }))
}
for (s in ["====", "A===", "YQ==Yg==", "YQ==", "wIA=", "w6k="]) {
 print(s + " => " + (match encoding.base64Decode(s) { RuntimeError.Message(m) => "ERROR " + m, v => f"{v:?}", _ => "ERROR" }))
}
"####,
            &[]
        ),
        r####"c080 => ERROR The decoded bytes are not valid UTF-8
e08080 => ERROR The decoded bytes are not valid UTF-8
eda080 => ERROR The decoded bytes are not valid UTF-8
f4908080 => ERROR The decoded bytes are not valid UTF-8
ff808080 => ERROR The decoded bytes are not valid UTF-8
c3a9 => "é"
==== => ERROR Base64 padding is only allowed at the end
A=== => ERROR Base64 padding is only allowed at the end
YQ==Yg== => ERROR Base64 padding is only allowed at the end
YQ== => "a"
wIA= => ERROR The decoded bytes are not valid UTF-8
w6k= => "é"
"####
    );
}

#[test]
fn json_rejects_malformed_numbers() {
    assert_eq!(
        stdout(
            r####"import std.json
for (s in ["01", "-01", "1.", "1.e2", "-.5", "1e999", "9007199254740993", "1e-9999", "0", "1.25", "-2e3"]) {
 print(s + " => " + (match json.parse(s) { RuntimeError.Message(m) => "ERROR " + m, v => json.stringify(v), _ => "ERROR" }))
}
"####,
            &[]
        ),
        r####"01 => ERROR JSON: a number cannot have a leading zero at byte 1.
-01 => ERROR JSON: a number cannot have a leading zero at byte 2.
1. => ERROR JSON: expected digits after the decimal point at byte 2.
1.e2 => ERROR JSON: expected digits after the decimal point at byte 2.
-.5 => ERROR JSON: expected a digit at byte 1.
1e999 => ERROR JSON: bad number 1e999 at byte 5.
9007199254740993 => 9007199254740992.0
1e-9999 => ERROR JSON: bad number 1e-9999 at byte 7.
0 => 0
1.25 => 1.25
-2e3 => -2000
"####
    );
}

/// A long dotted key nests as deeply as brackets do.
#[test]
fn toml_refuses_a_document_made_to_nest_without_end() {
    assert_eq!(
        stdout(
            r####"import std.toml
let deep := "a." * 100000 + "a"
for (text in [f"{deep} = 1", f"[{deep}]", f"x = {{ {deep} = 1 }}", "x = " + "[" * 100000, "a." * 200 + "a = 1"]) {
    print(match toml.parse(text) { Error(e) => e.message().contains("too deeply").text(), _ => "read" })
}
"####,
            &[],
        ),
        "true\ntrue\ntrue\ntrue\nread\n"
    );
}

#[test]
fn toml_rejects_what_toml_1_0_rejects() {
    assert_eq!(
        stdout(
            r####"import std.toml
print("0" + " => " + (match toml.parse("a = 1e_2") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("1" + " => " + (match toml.parse("a = 1_e2") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("2" + " => " + (match toml.parse("a = 0_1.0") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("3" + " => " + (match toml.parse("a = .5") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("4" + " => " + (match toml.parse("a = 1.") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("5" + " => " + (match toml.parse("a = 2026-99-99") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("6" + " => " + (match toml.parse("a = 25:99:99") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("7" + " => " + (match toml.parse("a = { x = 1, }") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("8" + " => " + (match toml.parse("[x]\na=1\n[x]\nb=2") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("9" + " => " + (match toml.parse("a = \"x\u0001y\"") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("10" + " => " + (match toml.parse("a = \"x\\ey\"") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("11" + " => " + (match toml.parse("a = [1]\n[[a]]") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
print("12" + " => " + (match toml.parse("a = [1]\n[[b]]\n[[b]]") { RuntimeError.Message(m) => "ERROR " + m, v => "ACCEPT", _ => "ERROR" }))
"####,
            &[]
        ),
        r####"0 => ERROR TOML line 1: `1e_2` is not a TOML number.
1 => ERROR TOML line 1: `1_e2` is not a TOML number.
2 => ERROR TOML line 1: `0_1.0` has a leading zero.
3 => ERROR TOML line 1: `.5` is not a TOML number.
4 => ERROR TOML line 1: `1.` is not a TOML number.
5 => ERROR TOML line 1: invalid date or time.
6 => ERROR TOML line 1: invalid date or time.
7 => ERROR TOML line 1: expected a key.
8 => ERROR TOML line 3: a table is declared twice.
9 => ERROR TOML contains an invalid control character.
10 => ERROR TOML line 1: unknown escape.
11 => ERROR TOML line 2: an inline table or array cannot be extended.
12 => ACCEPT
"####
    );
}

#[test]
fn dates_reject_impossible_offsets_and_seconds() {
    assert_eq!(
        stdout(
            r####"import std.datetime
for (s in ["2026-01-01T00:00:00+99:99", "2026-01-01T00:00:00+02:60", "2026-01-01T00:00:60Z", "2026-01-01T00:00:00+02:00"]) {
 print(s + " => " + (match datetime.parse(s) { RuntimeError.Message(m) => "ERROR " + m, t => datetime.format(t), _ => "ERROR" }))
}
"####,
            &[]
        ),
        r####"2026-01-01T00:00:00+99:99 => ERROR Invalid UTC offset in "2026-01-01T00:00:00+99:99".
2026-01-01T00:00:00+02:60 => ERROR Invalid UTC offset in "2026-01-01T00:00:00+02:60".
2026-01-01T00:00:60Z => ERROR "2026-01-01T00:00:60Z" has no valid HH:MM:SS time.
2026-01-01T00:00:00+02:00 => 2025-12-31T22:00:00Z
"####
    );
}

#[test]
fn file_errors_stay_in_the_result() {
    assert_eq!(
        stdout(
            r####"import std.fs
let path := "not-a-directory"
fs.writeFile(path, "data")?
print(match fs.createDirs(path) { RuntimeError.Io(m) => "ERROR " + m, _ => "SUCCESS" })
print(fs.isDir(path))
print(match fs.readFile("missing\u0000suffix") { RuntimeError.Io(m) => "ERROR " + m, _ => "OTHER" })
"####,
            &[]
        ),
        r####"ERROR Cannot create directory: a path component is not a directory or is inaccessible
false
ERROR A file path contains a NUL character
"####
    );
}

#[test]
fn format_specs_match_python() {
    assert_eq!(
        stdout(
            r####"let x := 1234.5678
print(f"{x:.2}")
print(f"{x:#.0f}")
print(f"{x:010,.2f}")
print(f"{12.0:#g}")
print(f"{42: }")
print(f"{42:+}")
print(f"{42: =8}")
let n : Nat = 18446744073709551615
print(f"{n:d}")
print(f"{n:x}")
print("[" + f"{42: }" + "]")
print("[" + f"{-3: }" + "]")
print("[" + f"{2.5: .1f}" + "]")
print("[" + "{: }".format(7) + "]")
"####,
            &[]
        ),
        r####"1.2e+03
1235.
001,234.57
12.0000
 42
+42
      42
18446744073709551615
ffffffffffffffff
[ 42]
[-3]
[ 2.5]
[ 7]
"####
    );
}

#[test]
fn parents_construct_records_reuse_compare_extend_text_bytes_and_errors() {
    assert_eq!(
        stdout(
            r####"import helpers
import std.fs
import std.test

// Parent construction
class Shape {
    public final name : String
    new(name : String) { this.name = name }
    public function describe() : String = "shape " + this.name
}
class Square extends Shape {
    public final side : Int
    new(side : Int) {
        super("square")
        this.side = side
    }
    @override public function describe() : String = super.describe() + f" of side {this.side}"
}
class Cube extends Square {
    new(side : Int) { super(side) }
    @override public function describe() : String = "cube, " + super.describe()
}
print(Square(3).describe())
print(Cube(2).describe())
print(Cube(2).name)

// Recursive enums are reused
enum Expr { Lit(Int), Add(Expr, Expr), Mul(Expr, Expr) }
function eval(e : Expr) : Int = match e {
    Lit(n) => n,
    Add(a, b) => eval(a) + eval(b),
    Mul(a, b) => eval(a) * eval(b),
}
let two := Lit(2)
let sum := Add(two, two)
let square := Mul(sum, sum)
print([two, two])
print(eval(square))
print(eval(Add(square, square)))

// Comparison syntax
record P(name : String, age : Int)
enum Level { Low, Mid, High }
print("apple" < "banana")
print("b" >= "a")
print(P("a", 2) < P("a", 3))
print((1, "z") > (1, "a"))
print(Low < High)
print([3, 1, 2].sorted() == [1, 2, 3])

// Exported extensions
print("hello".shout())
print([4, 5, 6].second())

// Text and binary data
let word := "é👩‍👩‍👧‍👦á🇦🇷"
print(word.chars().toList())
print(word.graphemes().toList())
print(word.graphemeLength())
print(word.length())
let bytes := Bytes([0, 255, 195, 169])?
print(bytes.toList())
print(bytes.toHex())
print(bytes.slice(2, 4).decodeUtf8()?)
print(bytes.get(9))
print("hé".bytes().toList())
fs.writeBytes("raw.bin", bytes)?
print(fs.readBytes("raw.bin")?.toList())
fs.remove("raw.bin")?
test.assertError(bytes.decodeUtf8())

// Errors
function fail() : Int or Error = Error("disk full")
function okay() : Int or Error = 7
match fail().withContext("saving notes") {
    Error(e) => {
        print(e)
        print(e.cause().isSome())
    },
    value => print(value),
}
match fail().mapError((move e : Error) => Error("mapped")) {
    Error(e) => print(e),
    value => print(value),
}
print(okay().mapError((move e : Error) => Error("no"))?)
print(okay().withContext("unused")?)
"####,
            &[(
                "helpers.kes",
                r####"extend String { public function shout(s : String) : String = s.toUpper() + "!" }
extend List { public function second(xs : List[Int]) : Int = xs.drop(1).take(1).sum() }
"####
            )]
        ),
        r####"shape square of side 3
cube, shape square of side 2
square
[Lit(2), Lit(2)]
16
32
true
true
true
true
true
true
HELLO!
5
[é, 👩, ‍, 👩, ‍, 👧, ‍, 👦, a, ́, 🇦, 🇷]
[é, 👩‍👩‍👧‍👦, á, 🇦🇷]
4
12
[0, 255, 195, 169]
00ffc3a9
é
None
[104, 195, 169]
[0, 255, 195, 169]
saving notes: RuntimeError.Message("disk full")
true
RuntimeError.Message("mapped")
7
7
"####
    );
}

#[test]
fn named_error_enums_take_context_and_mapped_errors() {
    assert_eq!(
        stdout(
            r####"class Doc { has Text
    public final title : String
    new(title : String) { this.title = title }
    public function text() : String = "Doc " + this.title }
enum AppError extends Error { NotFound(String), Bad }
function find(k : String) : Int or AppError = if k == "a" then 1 else NotFound(k)
function load(k : String) : Doc or AppError = if k == "a" then Doc("intro") else Bad
match find("z").withContext("loading settings") {
    Error(e) => print(e),
    v => print(v),
}
print(find("a").withContext("unused")?)
match load("z").mapError((move e : Error) => Error("replaced")) {
    Error(e) => print(e),
    d => print(d),
}
match load("a").withContext("unused") {
    Error(e) => print(e),
    d => print(d),
}
match Bad.context("plain") {
    e => print(e),
}
"####,
            &[]
        ),
        r####"loading settings: AppError.NotFound("z")
1
RuntimeError.Message("replaced")
Doc intro
plain: AppError.Bad
"####
    );
}

#[test]
fn immutable_recursive_enums_are_shared_safely() {
    assert_eq!(
        stdout(
            r####"enum Tree { Leaf, Node(String, Tree, Tree) }
enum Json { JNull, JStr(String), JArr(List[Json]) }
record Pair(left : Tree, right : Tree)
function insert(t : Tree, key : String) : Tree = match t {
    Leaf => Node(key, Leaf, Leaf),
    Node(k, l, r) => if key < k then Node(k, insert(l, key), r) else if key > k then Node(k, l, insert(r, key)) else t,
}
function size(t : Tree) : Int = match t { Leaf => 0, Node(_, l, r) => 1 + size(l) + size(r) }
function leftmost(t : Tree) : Tree = match t { Leaf => Leaf, Node(_, Leaf, _) => t, Node(_, l, _) => leftmost(l) }
function keys(t : Tree) : List[String] = match t { Leaf => [], Node(k, l, r) => keys(l) + [k] + keys(r) }
function mirror(t : Tree) : Tree = match t { Leaf => Leaf, Node(k, l, r) => Node(k, mirror(r), mirror(l)) }

let mut t := Leaf
for (w in "the quick brown fox jumps over the lazy dog".split(" ")) { t = insert(t, w) }
let snapshot := t
t = insert(t, "zebra")
print(size(snapshot))
print(size(t))
print(keys(leftmost(t)))
print(keys(mirror(snapshot)).take(3))
let pair := Pair(t, snapshot)
let copies := [pair, pair, Pair(Leaf, t)]
print(copies.map(p => size(p.left) + size(p.right)).toList())
let maybe : Option[Tree] = Some(t)
let again := maybe
print(match again { Some(x) => size(x), None => -1 })
let table := Map("a" => t, "b" => snapshot)
print(match table.get("b") { Some(x) => size(x), None => -1 })
let tup := (t, snapshot, "label")
let (first, second, label) := tup
print(size(first) + size(second))
print(label)
let doc := JArr([JStr("x"), JArr([JNull, JStr("y")])])
let docs := [doc, doc]
print(docs)
let mut chain := Leaf
for (i in range(2000)) { chain = Node(f"{i}", chain, Leaf) }
let kept := chain
chain = Leaf
print(size(kept))
"####,
            &[]
        ),
        r####"8
9
[brown, dog, fox, jumps, lazy, over]
[the, quick, over]
[17, 17, 9]
9
8
17
label
[JArr([JStr(x), JArr([JNull, JStr(y)])]), JArr([JStr(x), JArr([JNull, JStr(y)])])]
2000
"####
    );
}

#[test]
fn recursive_enums_print_inside_lists_and_copies_pass_together() {
    assert_eq!(
        stdout(
            r####"enum Json { JNull, JStr(String), JArr(List[Json]) }
let doc := JArr([JStr("x"), JNull])
print(doc)
print([doc])
print([JNull])
enum T2 { L, N(Int, T2) }
record P(a : T2, b : T2)
let t := N(1, L)
let s := t
print(P(t, s))
print(P(t, t))
function two(move a : T2, move b : T2) : Int = 2
print(two(t, t))
"####,
            &[]
        ),
        r####"JArr([JStr(x), JNull])
[JArr([JStr(x), JNull])]
[JNull]
P(a = N(1, L), b = N(1, L))
P(a = N(1, L), b = N(1, L))
2
"####
    );
}

#[test]
fn local_functions_return_views_of_captures() {
    assert_eq!(
        stdout(
            r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
class H { public var c : C
 new() { this.c = C(7) } }
function test() : Int {
    let a := Array.generate(2, i => C(i + 5))
    let h := H()
    function head() : C = a[0]
    function child() : C = h.c
    let get := head
    let first := head()
    let other := get()
    let kid := child()
    return first.n + other.n + kid.n
}
print(test())
"####,
            &[]
        ),
        r####"17
"####
    );
}

#[test]
fn functions_return_views_of_array_elements() {
    assert_eq!(
        stdout(
            r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
class H { public var c : C
 new() { this.c = C(7) } }
function head(a : Array[C]) : C = a[0]
function child(h : H) : C = h.c
let a := Array.generate(2, i => C(i + 5))
let h := H()
print(head(a).n + child(h).n)
"####,
            &[]
        ),
        r####"12
"####
    );
}

#[test]
fn callbacks_over_frame_locals_are_not_tail_calls() {
    assert_eq!(
        stdout(
            r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
function apply(f : () -> void) : void { f() }
function applyInt(f : () -> Int) : Int = f()
function test() : Int {
    let a := Array.generate(1, i => C(7))
    function grow() : void { a.append(C(9)) }
    function count() : Int = a.length()
    apply(grow)
    apply(grow)
    return applyInt(count)
}
print(test())
"####,
            &[]
        ),
        r####"3
"####
    );
}

#[test]
fn lambdas_over_frame_locals_are_not_tail_calls() {
    assert_eq!(
        stdout(
            r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
function applyInt(f : () -> Int) : Int = f()
function test() : Int {
    let a := Array.generate(1, i => C(7))
    let count := () => a.length()
    return applyInt(count)
}
print(test())
"####,
            &[]
        ),
        r####"1
"####
    );
}

#[test]
fn subclasses_may_set_inherited_fields_without_super() {
    assert_eq!(
        stdout(
            r####"class A { public var n : Int = 4
 new() {} }
class Bc extends A { new() {} }
print(Bc().n)
"####,
            &[]
        ),
        r####"4
"####
    );
}

#[test]
fn a_local_function_result_keeps_its_capture_borrowed() {
    refused(
        r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
class H { public var c : C
 new() { this.c = C(7) } }
function test() : Int {
    let h := H()
    function child() : C = h.c
    let first := child()
    h.c = C(99)
    first.n
}
print(test())
"####,
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn an_element_view_keeps_its_array_borrowed() {
    refused(
        r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
function head(a : Array[C]) : C = a[0]
function test() : Int {
    let a := Array.generate(2, i => C(i + 5))
    let first := head(a)
    a.append(C(1))
    return first.n
}
print(test())
"####,
        "E_BORROW_CONFLICT",
    );
}

#[test]
fn a_subclass_must_run_the_parent_constructor() {
    refused(
        r####"class A { public final n : Int
 public final s : String
 new(n : Int) { this.n = n
 this.s = "set" } }
class Bc extends A { new() {} }
print(Bc().n)
print(Bc().s)
"####,
        "E_SUPER_REQUIRED",
    );
}

#[test]
fn a_grandparent_field_also_needs_super() {
    refused(
        r####"class A { public var a : Int
 new() { this.a = 1 } }
class B extends A { public var b : Int
 new() { this.a = 2
 this.b = 3 } }
class Cc extends B { new() { this.b = 4 } }
"####,
        "E_SUPER_REQUIRED",
    );
}

#[test]
fn super_must_come_first_once() {
    refused(
        r####"class A { public final n : Int
 new(n : Int) { this.n = n } }
class Bc extends A { new() { super(1)
 super(2) } }
"####,
        "E_SUPER_POSITION",
    );
}

#[test]
fn super_needs_a_parent() {
    refused(
        r####"class A { new() { super() } }
"####,
        "E_SUPER_CONTEXT",
    );
}

#[test]
fn an_enum_holding_a_class_still_moves() {
    refused(
        r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
enum B { Hold(C) }
let b := Hold(C(1))
let both := [b, b]
"####,
        "E_USE_AFTER_MOVE",
    );
}

#[test]
fn classes_without_comparable_have_no_order() {
    refused(
        r####"class C { public var n : Int
 new(n : Int) { this.n = n } }
print(C(1) < C(2))
"####,
        "E_OPERATOR_TRAIT",
    );
}

#[test]
fn skip_needs_a_test() {
    refused(
        r####"@skip
function f() : void {}
"####,
        "E_ATTRIBUTE_CONTEXT",
    );
}

/// Every case in Unicode's GraphemeBreakTest.txt for Unicode 17 splits as UAX #29 says.
#[test]
fn graphemes_pass_the_unicode_conformance_file() {
    let fixture = include_str!("fixtures/GraphemeBreakTest-17.0.0.txt");
    let mut literals = vec![];
    let mut expected = String::new();
    for line in fixture.lines() {
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        let mut literal = String::from("\"");
        let mut sizes = vec![];
        let mut current = 0;
        for token in line.split_whitespace().skip(1) {
            match token {
                "÷" => {
                    sizes.push(current.to_string());
                    current = 0;
                }
                "×" => {}
                code => {
                    let code = u32::from_str_radix(code, 16).unwrap();
                    let mut units = [0; 2];
                    for unit in char::from_u32(code).unwrap().encode_utf16(&mut units) {
                        literal.push_str(&format!("\\u{unit:04x}"));
                    }
                    current += 1;
                }
            }
        }
        literal.push('"');
        literals.push(literal);
        expected.push_str(&format!("[{}]\n", sizes.join(", ")));
    }
    assert!(literals.len() > 700, "{}", literals.len());
    let source = format!(
        "let cases := [{}]\nfor (s in cases) {{\n    print(s.graphemes().map(g => g.length()).toList())\n}}\n",
        literals.join(",\n")
    );
    assert_eq!(stdout(&source, &[]), expected);
}

/// A `move` lambda that keeps a borrowed function parameter needs that parameter
/// declared `move`; a plain lambda needs `move` itself. Each hint says which.
#[test]
fn lambda_escape_hints_name_the_missing_move() {
    let output = run(
        "function compose(a : (Int) -> Int, b : (Int) -> Int) : (Int) -> Int = move x => b(a(x))\n",
        &[],
        "check",
    );
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("E_LAMBDA_ESCAPE")
            && text.contains("Declare the borrowed parameter as `move name : Type`"),
        "{text}"
    );
    let output = run(
        "function greet(name : String) : () -> String = () => \"hi \" + name\n",
        &[],
        "check",
    );
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(
        text.contains("E_LAMBDA_ESCAPE") && text.contains("Write `move` before a lambda"),
        "{text}"
    );
}

const JOB: &str = r####"class Job { public var n : Int
 public final name : String
 new(n : Int) { this.n = n
 this.name = f"job {n}" }
 public mut function bump() : void { this.n = this.n + 1 } }
class Team { public var lead : Job
 public var jobs : List[Job]
 public var slots : Array[Job]
 new(n : Int) { this.lead = Job(n)
 this.jobs = [Job(n), Job(n + 1)]
 this.slots = Array.generate(2, i => Job(i)) }
 public function second() : Job = this.jobs[1] }
function change(mut job : Job) : void { job.n = 50 }
"####;

#[test]
fn a_list_lends_an_item_that_moves() {
    let source = format!(
        "{JOB}{}",
        r####"let teams := [Team(1), Team(5)]
print(teams[1].jobs[1].name)
print(teams[1].second().name)
print(teams[0].slots[1].name)
let kept := range(4).map(i => Job(i)).toList()[3]
print(kept.name)
let slot := Array.generate(4, i => Job(i))[3]
let noise := range(50).map(i => f"text {i}").toList()
print(slot.name)
let table := Array.generate(2, i => [Job(i), Job(i + 10)])
print(table[1][1].name)
let option := [Job(3), Job(6)].get(1)
match option { Some(job) => print(job.name), None => print("none"), }
match teams.get(2) { Some(team) => print(team.lead.name), None => print("none"), }
match teams.get(0 - 1) { Some(team) => print(team.lead.name), None => print("none"), }
function firstOf[T](xs : List[T]) : T = xs[0]
print(firstOf(teams[1].jobs).name)
print(firstOf([3, 4]))
"####
    );
    let output = run(&source, &[], "run");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .collect::<Vec<_>>(),
        [
            "job 6", "job 6", "job 1", "job 3", "job 3", "job 11", "job 6", "none", "none",
            "job 5", "3"
        ]
    );
}

#[test]
fn a_list_index_past_the_end_stops_the_program() {
    let output = run(
        &format!("{JOB}let jobs := [Job(4)]\nprint(jobs[3].n)\n"),
        &[],
        "run",
    );
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("List index out of bounds"), "{error}");
}

#[test]
fn an_item_lent_by_a_list_never_changes() {
    for change in [
        "teams[0].lead = Job(9)",
        "teams[0].lead.n = 9",
        "teams[0].lead.n += 9",
        "teams[0].slots[1] = Job(3)",
        "teams[0].slots[1].n = 3",
        "teams[0].slots.append(Job(3))",
        "teams[0].lead.bump()",
        "change(teams[0].lead)",
    ] {
        refused(
            &format!("{JOB}let teams := [Team(1)]\n{change}\n"),
            "E_LIST_WRITE",
        );
    }
    for change in [
        "jobs[0].bump()",
        "change(jobs[0])",
        "let job := jobs[0]\njob.n = 4",
    ] {
        refused(
            &format!("{JOB}let jobs := [Job(1)]\n{change}\n"),
            "E_MUT_PARAMETER",
        );
    }
}

#[test]
fn an_item_view_keeps_its_list_borrowed() {
    for read in ["let job := jobs[0]", "let job := jobs.get(0)"] {
        refused(
            &format!(
                "{JOB}function f() : void {{\n let mut jobs := [Job(1)]\n {read}\n jobs = [Job(2)]\n let last := job\n}}\nf()\n"
            ),
            "E_BORROW_CONFLICT",
        );
    }
    refused(
        &format!(
            "{JOB}function f() : Job {{\n let jobs := [Job(1)]\n return jobs[0]\n}}\nprint(f().n)\n"
        ),
        "E_BORROW_ESCAPE",
    );
    refused(
        &format!(
            "{JOB}let jobs := [Job(1)]\nlet mut kept := Array.generate(1, i => Job(i))\nkept.append(jobs[0])\n"
        ),
        "E_MOVE_BORROWED",
    );
}

#[test]
fn an_error_has_words_for_a_person() {
    let output = run(
        r#"
enum Shop extends Error { Empty(String), Closed }
function f(n : Int) : Int or Error = match n {
    0 => Error("plain \"words\""),
    1 => Shop.Empty("milk"),
    2 => Shop.Closed,
    3 => RuntimeError.Io("no disk").context("saving").context("notes"),
    _ => n,
}
for (i in 0..5) { match f(i) { Error(e) => print(e.message()), n => print(n) } }
f(3)?
"#,
        &[],
        "run",
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "plain \"words\"\nShop.Empty(\"milk\")\nShop.Closed\nnotes: saving: no disk\n4\n"
    );
    // A script that fails at its top level shows the same words.
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(
        errors.contains("error: notes: saving: no disk\n"),
        "{errors}"
    );
}

/// A generic function may get `void` for its type parameter. Nothing is passed for it, and the
/// other arguments keep their own places.
#[test]
fn a_generic_function_takes_what_a_function_without_a_result_gives() {
    let output = stdout(
        r#"import std.json
function id[T](value : T) : T = value
function second[A, B](a : A, b : B) : B = b
function twice[T](run : () -> T with Effects, use : (value : T) -> void with Effects) : void with Effects {
    use(run())
    use(run())
}
function say() : void with Effects = print("said")
function text[T : json.Codable](value : T) : String = json.encode(value)
function maybe[T](move value : T, fail : Bool) : T or Error = if fail then Error("no") else value
class Crate[T] { var value : T
    new(move value : T) { this.value = value }
    public function get() : T = this.value }
id(say())
print(second(say(), 3))
print(second(3, 4))
second(5, say())
print(text(say()))
print(text(id(7)))
match maybe(say(), false) { Error(e) => print(e.message()), _ => print("fine") }
match maybe(say(), true) { Error(e) => print(e.message()), _ => print("fine") }
twice(() => 4, value => print(value))
"#,
        &[],
    );
    assert_eq!(
        output,
        "said\nsaid\n3\n4\nsaid\nsaid\nnull\n7\nsaid\nfine\nsaid\nno\n4\n4\n"
    );
    let output = stdout(
        r#"class Item { public var n : Int = 4 }
class Shelf {
    private var items : Array[Item]
    new() { this.items = Array.empty() }
    public function size() : Int = this.items.length()
    public mut function add(move item : Item) : void { this.items.append(item) }
    public mut function swap(proof ready : this.size() > 0, move item : Item) : Int {
        let last := this.size() - 1
        let old := this.items[last].n
        this.items[last] = item
        old
    }
    public function first() : Int = this.items[0].n
}
let mut shelf := Shelf()
shelf.add(Item())
let other := Item()
other.n = 9
if shelf.size() > 0 {
    let known := proof shelf.size() > 0
    print(shelf.swap(known, other))
    print(shelf.first())
}
"#,
        &[],
    );
    assert_eq!(output, "4\n9\n");
    let refused = run(
        "function say() : void with Effects = print(\"x\")\nlet o := Some(say())\n",
        &[],
        "run",
    );
    let refused = String::from_utf8_lossy(&refused.stderr);
    assert!(
        refused.contains("`void` has no value, so nothing can store it."),
        "{refused}"
    );
}

#[test]
fn the_expected_result_types_a_lambda_of_an_overloaded_call() {
    let output = stdout(
        r#"class Notes { public var all : List[String] = [] }
record Tool[S](run : (mut state : S, input : String) -> Int with Effects)
record Offer[S](tools : List[Tool[S]])
function tool[S](move run : (mut state : S, input : String) -> Int with Effects) : Tool[S] = Tool(run)
function tool[S](move run : (mut state : S) -> Int with Effects) : Tool[S] =
    Tool(move (mut s : S, _input : String) => run(s))
function offer[S](move tools : List[Tool[S]]) : Offer[S] = Offer(tools)
function use[S](mut state : S, offer : Offer[S]) : void with Effects {
    for (tool in offer.tools) {
        let run := tool.run
        print(run(state, "milk"))
    }
}
let named : List[Tool[Notes]] = [tool((s, text) => { s.all = s.all + [text, text]
    s.all.length() })]
use(Notes(), Offer(named))
use(Notes(), offer([tool((s, text) => { s.all = s.all + [text]
    s.all.length() }), tool(s => s.all.length() + 10)]))
"#,
        &[],
    );
    assert_eq!(output, "2\n1\n11\n");
}

#[test]
fn a_part_of_a_union_can_go_to_a_callback() {
    let source = r#"class Held { public var n : Int = 7 }
class Keep {
    public final f : (answer : String or Error) -> void with Effects
    public final g : (answer : Held or Error) -> Int
    new(move f : (answer : String or Error) -> void with Effects, move g : (answer : Held or Error) -> Int) {
        this.f = f
        this.g = g
    }
}
function pass(f : (answer : String or Error) -> Int or Error, said : String or Error) : Int or Error = f(said)
let k := Keep(
    (answer : String or Error) => match answer { Error(e) => { print("bad " + e.message()) }, t => { print("good " + t) } },
    (answer : Held or Error) => match answer { Error(_) => 0, h => h.n },
)
let kept := Error("kept " + "alive")
k.f(kept)
k.f(kept)
k.f("a" + "b")
k.f(Error("new"))
print(kept.message())
print(k.g(kept))
print(pass((answer : String or Error) => match answer { Error(_) => 1, _ => 2 }, kept)?)
print(kept.message())
"#;
    assert_eq!(
        stdout(source, &[]),
        "bad kept alive\nbad kept alive\ngood ab\nbad new\nkept alive\n0\n1\nkept alive\n"
    );
}

#[test]
fn a_double_prints_the_fewest_digits_that_read_back() {
    let numbers = [
        "0.1",
        "52.52",
        "-0.5",
        "0.0001",
        "1e-05",
        "0.30000000000000004",
        "0.3333333333333333",
        "2.2",
        "123456.789",
        "999999999999999.9",
        "1000000000000000.0",
        "9007199254740992.0",
        "12345678901234568.0",
        "1e+17",
        "1e+22",
        "1.7976931348623157e+308",
        "2.2250738585072014e-308",
        "5e-324",
        "-0.0",
        "0.015625",
        "-73091527877058.12",
        "6.62607015e-34",
    ];
    let source: String = numbers
        .iter()
        .map(|n| format!("print({})\nprint(parseDouble(\"{n}\")? == {n})\n", n))
        .collect();
    let expected: String = numbers.iter().map(|n| format!("{n}\ntrue\n")).collect();
    assert_eq!(stdout(&source, &[]), expected);
}
